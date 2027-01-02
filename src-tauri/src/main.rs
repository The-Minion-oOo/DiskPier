//! DiskPier's window. The page asks for everything by number, and only
//! `diskpier-clean` can delete a person's files.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clearing;
mod leftover;
mod limits;
mod offers;
mod results;
mod scanning;
mod settings;
mod startup;
mod taskbar;
mod toast;
mod tray;
mod update;

use std::{
    env,
    path::PathBuf,
    process::ExitCode,
    sync::{
        Mutex, MutexGuard, RwLock, TryLockError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    ipc::Channel, webview::PageLoadEvent, window::Color,
};

use clearing::{Clearing, Outcome};
use diskpier_clean::Entry;
use diskpier_core::{drives, space};
use results::{Results, Summary};
use scanning::Running;
use settings::Settings;

const WINDOW: &str = "main";
const PROJECT: &str = "https://github.com/The-Minion-oOo/DiskPier";

struct App {
    data: PathBuf,
    settings: Mutex<Settings>,
    results: RwLock<Option<Results>>,
    running: Running,
    clearing: Clearing,
    /// Held by a scan, a check or a clearing, so there is only one at a time.
    work: Mutex<()>,
    /// Held while a window is being made, so two clicks don't make two. A quiet scan
    /// holds it while it starts, so a new window always knows about it.
    opening: Mutex<()>,
    /// The page a new window shows first.
    first: Mutex<Option<&'static str>>,
    /// Held while limits are compared with what was told before.
    telling: Mutex<()>,
    update: update::Found,
    /// Whether there is a note about the installer that is about to start.
    noted: AtomicBool,
}

type Answer<T> = Result<T, String>;

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_secs() as i64
}

/// Rust sends the page JSON text it has already made, because the rows belong to
/// results that another scan may replace.
fn json(value: &impl Serialize) -> Answer<tauri::ipc::Response> {
    serde_json::to_string(value)
        .map(tauri::ipc::Response::new)
        .map_err(|e| e.to_string())
}

impl App {
    fn new(data: PathBuf, clearing: Clearing, settings: Settings) -> Self {
        Self {
            clearing,
            data,
            settings: Mutex::new(settings),
            results: RwLock::default(),
            running: Running::default(),
            work: Mutex::default(),
            opening: Mutex::default(),
            first: Mutex::default(),
            telling: Mutex::default(),
            update: update::Found::default(),
            noted: AtomicBool::new(false),
        }
    }

    /// A crash in something that had this to itself doesn't keep others waiting for good.
    fn try_alone(&self) -> Option<MutexGuard<'_, ()>> {
        match self.work.try_lock() {
            Ok(alone) => Some(alone),
            Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    fn alone(&self) -> Answer<MutexGuard<'_, ()>> {
        // Something that was told to stop may need a moment.
        let asked = Instant::now();
        loop {
            if self.clearing.has_ended() {
                return Err("DiskPier is closing.".into());
            }
            if let Some(alone) = self.try_alone() {
                return Ok(alone);
            }
            if asked.elapsed() > Duration::from_secs(5) {
                return Err("DiskPier is still busy with something else.".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Changes the settings, here and in their file.
    fn set(&self, change: impl FnOnce(&Settings) -> Settings) -> Answer<Settings> {
        let mut settings = self.settings.lock().unwrap();
        let new = change(&settings);
        new.save(&self.data)
            .map_err(|e| format!("Couldn't save the settings: {e}"))?;
        settings.clone_from(&new);
        Ok(new)
    }

    fn drive(&self) -> char {
        let chosen = self.settings.lock().unwrap().drive;
        chosen.unwrap_or_else(scanning::system_drive)
    }

    fn load(&self) {
        let results = Results::load(&scanning::results_file(&self.data, self.drive()));
        *self.results.write().unwrap() = results;
    }

    /// The only drive that folders can be cleared on, because they are first moved to
    /// DiskPier's own folder.
    fn clears(&self) -> Option<char> {
        let first = self.data.to_str()?.chars().next()?;
        Some(first.to_ascii_uppercase())
    }

    /// Before anything on a drive is deleted or put back.
    fn doubt(&self, drive: char) -> Answer<()> {
        Results::doubt(&scanning::results_file(&self.data, drive))
            .map_err(|e| format!("Nothing was touched, because DiskPier can't save anything: {e}"))
    }

    /// Reads the last scan again if it was forgotten.
    fn recall(&self) {
        if self.results.read().unwrap().is_none() {
            self.load();
        }
    }

    /// Gives the memory back while there is no window. The file still has them.
    fn forget(&self) {
        *self.results.write().unwrap() = None;
    }

    /// Whether the last scan is a day old, or there is none.
    fn is_day_old(&self) -> bool {
        let at = Results::time(&scanning::results_file(&self.data, self.drive()));
        at.is_none_or(|at| !(0..86_400).contains(&(now() - at)))
    }

    /// The page's numbers mean something only for the scan they came from.
    fn with<T>(&self, at: i64, f: impl FnOnce(&Results) -> Answer<T>) -> Answer<T> {
        self.recall();
        match &*self.results.read().unwrap() {
            Some(r) if r.summary.at == at => f(r),
            _ => Err("There is a newer scan. Try again.".into()),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Start<'a> {
    settings: Settings,
    drive: char,
    drives: Vec<char>,
    /// The only drive that folders can be cleared on.
    clears: Option<char>,
    startup: bool,
    /// Only made-up projects can be cleared.
    practice: bool,
    /// The page to show first.
    first: Option<&'static str>,
    version: &'a str,
    summary: Option<&'a Summary>,
    cleared: Vec<Entry>,
    /// Whether this build can update itself.
    updates: bool,
    /// The page sends this number back when it wants to install something.
    window: Option<u64>,
    update: offers::View,
}

#[tauri::command(async)]
fn start(handle: AppHandle, app: State<App>) -> Answer<tauri::ipc::Response> {
    app.recall();
    let results = app.results.read().unwrap();
    json(&Start {
        settings: app.settings(),
        drive: app.drive(),
        drives: drives(),
        clears: app.clears(),
        startup: startup::is_on(),
        practice: app.clearing.practice,
        first: app.first.lock().unwrap().take(),
        version: env!("CARGO_PKG_VERSION"),
        summary: results.as_ref().map(|r| &r.summary),
        cleared: app.clearing.history(),
        updates: update::is_possible(&handle),
        window: app.update.window(),
        update: app.update.view(),
    })
}

#[tauri::command(async)]
fn review(app: State<App>, at: i64, cause: Option<u32>) -> Answer<tauri::ipc::Response> {
    app.with(at, |r| json(&r.items(cause)))
}

#[tauri::command(async)]
fn made_by(app: State<App>, at: i64, agent: String) -> Answer<tauri::ipc::Response> {
    app.with(at, |r| json(&r.made_by(&agent)))
}

#[tauri::command(async)]
fn folders(app: State<App>, at: i64, id: Option<usize>) -> Answer<tauri::ipc::Response> {
    app.with(at, |r| match id {
        None => json(&r.top()),
        Some(id) => json(&r.inside(id).ok_or("That folder isn't in this scan.")?),
    })
}

#[tauri::command(async)]
fn find(app: State<App>, at: i64, text: &str) -> Answer<tauri::ipc::Response> {
    app.with(at, |r| json(&r.find(text)))
}

/// Shows something from the scan in File Explorer. The page sends its number, never
/// a path, and nothing is opened or started.
#[tauri::command(async)]
fn show(
    app: State<App>,
    at: Option<i64>,
    item: Option<usize>,
    folder: Option<usize>,
    lost: Option<usize>,
    job: Option<usize>,
) -> Answer<()> {
    let path = match (lost, job) {
        (Some(n), _) => app.clearing.lost(n),
        (_, Some(n)) => app.clearing.held(n),
        _ => app.with(at.unwrap_or_default(), |r| {
            Ok(item.map_or_else(|| r.folder_path(folder?), |i| r.item_path(i)))
        })?,
    };
    let path = path.ok_or("That folder isn't in this scan.")?;
    if !path.is_dir() {
        return Err("That folder isn't there any more.".into());
    }
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(|e| e.to_string())
}

/// `false` means the scan was stopped.
#[tauri::command(async)]
fn scan(handle: AppHandle, app: State<App>, progress: Channel<Option<u64>>) -> Answer<bool> {
    let _alone = app.alone()?;
    let drive = app.drive();
    let process = app.running.start(drive)?;
    if handle.get_webview_window(WINDOW).is_none() {
        // Closed a moment ago, before there was anything to stop.
        app.running.stop();
    }
    let done = app.running.follow(process, |folders| {
        let _ = progress.send(folders);
    })?;
    if done {
        let new = Results::load(&scanning::results_file(&app.data, drive));
        let new = new.ok_or("Couldn't read the results.")?;
        let free = new.summary.free;
        *app.results.write().unwrap() = Some(new);
        tray::tell(&handle, free, true);
    }
    Ok(done)
}

#[tauri::command(async)]
fn stop(app: State<App>) {
    app.running.stop();
}

/// Looks at the chosen things as they are now. Changes nothing. `null` if stopped.
#[tauri::command(async)]
fn check(
    app: State<App>,
    at: i64,
    ids: Vec<usize>,
    dialog: u64,
    progress: Channel<usize>,
) -> Answer<tauri::ipc::Response> {
    let control = app.clearing.control(dialog);
    app.clearing.show(dialog, &control);
    let _alone = app.alone()?;
    let wanted = app.with(at, |r| {
        let path = |id| r.clearable(id).map(|p| (id, p));
        let found: Option<Vec<_>> = ids.into_iter().map(path).collect();
        found.ok_or_else(|| "One of those can't be cleared.".into())
    })?;
    json(
        &app.clearing
            .check(at, wanted, &control, |n| drop(progress.send(n)))?,
    )
}

#[derive(Serialize)]
struct Cleared {
    outcomes: Vec<Outcome>,
    free: u64,
    /// How much more free space there is. Other programs change this all the time.
    gained: i64,
    /// Why the new sizes couldn't be saved. What was cleared is gone either way.
    unsaved: Option<String>,
}

/// Exists while files are being moved or deleted. A window closed meanwhile only
/// hides, and closes for real once everything is saved.
struct Deleting(AppHandle);

impl Deleting {
    fn start(handle: AppHandle) -> Self {
        let app = handle.state::<App>();
        app.clearing.running.store(true, Relaxed);
        Self(handle)
    }
}

impl Drop for Deleting {
    fn drop(&mut self) {
        let app = self.0.state::<App>();
        app.clearing.running.store(false, Relaxed);
        let window = self.0.get_webview_window(WINDOW);
        if let Some(window) = window.filter(|w| w.is_visible().is_ok_and(|v| !v)) {
            let _ = window.destroy();
        }
    }
}

/// Deletes for good what the last check approved, and nothing else.
#[tauri::command(async)]
fn clear(
    handle: AppHandle,
    app: State<App>,
    token: u64,
    dialog: u64,
    progress: Channel<usize>,
) -> Answer<tauri::ipc::Response> {
    let control = app.clearing.control(dialog);
    app.clearing.show(dialog, &control);
    let _alone = app.alone()?;
    app.doubt(app.drive())?;
    let _deleting = Deleting::start(handle);
    let free = |drive| space(format!("{drive}:\\").as_ref()).map_or(0, |s| s.free);
    let before = free(app.drive());
    let (at, outcomes) = (app.clearing).clear(token, &control, |n| drop(progress.send(n)))?;
    // What was cleared is gone, whatever happens from here on. So nothing is an error.
    let (mut now, mut unsaved) = (free(app.drive()), None);
    if let Some(results) = app.results.write().unwrap().as_mut()
        && results.summary.at == at
    {
        let drive = results.summary.drive;
        now = free(drive);
        unsaved = clearing::take_off(&outcomes, results, now, |r| {
            r.save(&scanning::results_file(&app.data, drive))
        });
    }
    json(&Cleared {
        outcomes,
        free: now,
        gained: now as i64 - before as i64,
        unsaved,
    })
}

/// Stops before the next folder. The one being cleared is finished first.
#[tauri::command(async)]
fn stop_clearing(app: State<App>, dialog: u64) {
    app.clearing.halt(dialog);
}

/// Nobody is reading it any more. A preview that wasn't agreed to is forgotten.
#[tauri::command(async)]
fn close_dialog(app: State<App>, dialog: u64) {
    app.clearing.close(dialog);
}

#[tauri::command(async)]
fn leftovers(app: State<App>, dialog: u64) -> Answer<tauri::ipc::Response> {
    let control = app.clearing.control(dialog);
    let _alone = app.alone()?;
    let left = app.clearing.leftovers()?;
    if !left.is_empty() {
        app.clearing.show(dialog, &control);
    }
    json(&left)
}

#[tauri::command(async)]
fn settle(handle: AppHandle, app: State<App>, undo: bool, dialog: u64) -> Answer<Vec<PathBuf>> {
    let control = app.clearing.control(dialog);
    app.clearing.show(dialog, &control);
    let _alone = app.alone()?;
    if let Some(drive) = app.clears() {
        app.doubt(drive)?;
    }
    let _deleting = Deleting::start(handle);
    app.clearing.settle(undo)
}

#[tauri::command(async)]
fn save_settings(handle: AppHandle, app: State<App>, settings: Settings) -> Answer<()> {
    let new = app.set(|old| old.changed(settings))?;
    if let Some(window) = handle.get_webview_window(WINDOW) {
        window
            .set_theme(new.theme.theme())
            .map_err(|e| e.to_string())?;
    }
    if !new.tray {
        startup::set(false)
            .map_err(|e| format!("Couldn't change what starts with Windows: {e}"))?;
    }
    tray::set(&handle, new.tray).map_err(|e| e.to_string())
}

/// Starting with Windows makes sense only with the icon by the clock.
#[tauri::command(async)]
fn start_with_windows(app: State<App>, on: bool) -> Answer<()> {
    startup::set(on && app.settings().tray)
        .map_err(|e| format!("Couldn't change what starts with Windows: {e}"))
}

/// Shows another drive. Its last scan, if there is one, is read when the page asks.
#[tauri::command(async)]
fn choose_drive(app: State<App>, drive: char) -> Answer<()> {
    let _alone = app.alone()?;
    if !drives().contains(&drive) {
        return Err(format!("{drive}: isn't there any more."));
    }
    app.set(|old| Settings {
        drive: Some(drive).filter(|d| *d != scanning::system_drive()),
        ..old.clone()
    })?;
    app.forget();
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Page {
    Project,
    Label,
    /// What is new in the version that the last check found.
    News,
}

/// Opens one of the project's own pages in the browser. The page can't send an address.
#[tauri::command(async)]
fn project_page(app: State<App>, page: Page) -> Answer<()> {
    let address = match page {
        Page::Project => PROJECT.to_owned(),
        Page::Label => format!("{PROJECT}/issues/new?template=wrong_label.yml"),
        Page::News => update::notes(&app.update).ok_or("Check for updates first.")?,
    };
    tauri_plugin_opener::open_url(address, None::<&str>).map_err(|e| e.to_string())
}

/// Waiting for GitHub must not hold up the other commands.
async fn aside<T: Send + 'static>(job: impl FnOnce() -> Answer<T> + Send + 'static) -> Answer<T> {
    let done = tauri::async_runtime::spawn_blocking(job).await;
    done.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn look_for_update(handle: AppHandle, asked: bool) -> Answer<update::Looked> {
    aside(move || update::look(&handle, asked)).await
}

/// Installs one offer, if the window that asks for it stays open until then. It only
/// returns if that didn't work.
#[tauri::command]
async fn install_update(
    handle: AppHandle,
    window: u64,
    offer: u64,
    progress: Channel<offers::View>,
) -> Answer<update::Stopped> {
    aside(move || Ok(update::install(&handle, window, offer, &progress))).await
}

/// Stops a download, or the wait for its turn.
#[tauri::command(async)]
fn cancel_update(app: State<App>, window: u64) -> offers::View {
    app.update.cancel(window);
    app.update.view()
}

#[tauri::command(async)]
fn put_off_update(app: State<App>, offer: u64) -> offers::View {
    app.update.later(offer);
    app.update.view()
}

/// A scan without a window. A window that opens meanwhile stops it.
fn scan_quietly(handle: &AppHandle) -> Answer<bool> {
    let app = handle.state::<App>();
    let opening = app.opening.lock().unwrap();
    let Some(_alone) = app.try_alone() else {
        return Ok(false);
    };
    if app.clearing.has_ended() || handle.get_webview_window(WINDOW).is_some() {
        return Ok(false);
    }
    let process = app.running.start(app.drive())?;
    drop(opening);
    let done = app.running.follow(process, |_| {})?;
    if done {
        app.load();
    }
    Ok(done)
}

/// Shows the window, and makes it first if there is none. `page` is where a new one
/// starts.
fn open_at(handle: &AppHandle, page: Option<&'static str>) {
    let handle = handle.clone();
    // Windows can hang when a window is made while it handles a click.
    thread::spawn(move || {
        let app = handle.state::<App>();
        let _one = app.opening.lock().unwrap();
        if let Some(window) = handle.get_webview_window(WINDOW) {
            if let Some(page) = page {
                // The names are fixed in this file, so nothing else can get in here.
                let _ = window.eval(format!("visit('{page}')"));
            }
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
        *app.first.lock().unwrap() = page;
        app.running.stop();
        if open_window(&handle).is_err() && !app.settings().tray {
            handle.exit(1);
        }
    });
}

/// Ends the program. A folder that is being cleared is finished first.
fn quit(handle: &AppHandle) {
    let handle = handle.clone();
    thread::spawn(move || {
        let app = handle.state::<App>();
        app.update.end();
        app.clearing.end();
        app.running.stop();
        // Whoever holds this is saving something, or moving a person's files.
        let _last = app.work.lock();
        handle.exit(0);
    });
}

fn open_window(handle: &AppHandle) -> tauri::Result<()> {
    let settings = handle.state::<App>().settings();
    let number = handle.state::<App>().update.open();
    let (width, height, maximized) = settings.window.unwrap_or((1180.0, 820.0, false));
    let window = WebviewWindowBuilder::new(handle, WINDOW, WebviewUrl::default())
        .title("DiskPier")
        .inner_size(width, height)
        .min_inner_size(360.0, 420.0)
        .maximized(maximized)
        .prevent_overflow()
        .center()
        .theme(settings.theme.theme())
        // Shown once there is something to see, so it doesn't flash.
        .visible(false)
        .on_page_load(move |window, page| match page.event() {
            // F5 makes a new page too, which knows nothing of what the old one agreed to.
            PageLoadEvent::Started => {
                let app = window.state::<App>();
                app.update.cancel(number);
                app.clearing.stop();
                app.running.stop();
            }
            PageLoadEvent::Finished => {
                let _ = window.show();
                let _ = window.set_focus();
            }
        })
        .build()?;
    let handle = handle.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            let app = handle.state::<App>();
            let Some(window) = handle.get_webview_window(WINDOW) else {
                return;
            };
            remember_size(&app, &window);
            // It may come back before it is really gone, but not with this permission.
            app.update.cancel(number);
            if app.clearing.running.load(Relaxed) {
                // Finish the folder being cleared first. `Deleting` then closes it.
                app.clearing.stop();
                api.prevent_close();
                let _ = window.hide();
                if !app.clearing.running.load(Relaxed) {
                    // It finished just now, and saw a window that was still visible.
                    let _ = window.destroy();
                }
            }
        }
        WindowEvent::Destroyed => {
            let app = handle.state::<App>();
            // There may be a new window already, and this is none of its business.
            if !app.update.close(number) {
                return;
            }
            app.clearing.stop();
            app.running.stop();
            // Not here: something may still be reading them.
            let handle = handle.clone();
            thread::spawn(move || handle.state::<App>().forget());
        }
        _ => {}
    });
    let dark = window.theme()? == tauri::Theme::Dark;
    let back = if dark {
        Color(20, 22, 25, 255)
    } else {
        Color(243, 247, 252, 255)
    };
    window.set_background_color(Some(back))
}

/// The next window opens at the same size. A failure isn't worth a message.
fn remember_size(app: &App, window: &tauri::WebviewWindow) {
    let size = || -> tauri::Result<_> {
        let maximized = window.is_maximized()?;
        let size = window.inner_size()?.to_logical(window.scale_factor()?);
        Ok((size.width, size.height, maximized))
    };
    // A minimized window says it has no size at all.
    if window.is_minimized().unwrap_or(true) {
        return;
    }
    let Ok((width, height, maximized)) = size() else {
        return;
    };
    let _ = app.set(|old| {
        // A maximized window goes back to the size it had before.
        let (width, height) = match old.window {
            Some((w, h, _)) if maximized => (w, h),
            None if maximized => (1180.0, 820.0),
            _ => (width, height),
        };
        Settings {
            window: Some((width, height, maximized)),
            ..old.clone()
        }
        .tidy()
    });
}

fn main() -> ExitCode {
    if let Some(code) = scanning::child() {
        return code;
    }
    let Some(data) = scanning::data() else {
        return ExitCode::FAILURE;
    };
    let hidden = env::args().nth(1).is_some_and(|a| a == startup::FLAG);
    let settings = Settings::load(&data);
    if hidden && !settings.tray {
        return ExitCode::SUCCESS;
    }
    let built = tauri::Builder::default()
        // Two windows would scan and save at the same time.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if args.get(1).is_none_or(|a| a != startup::FLAG) {
                open_at(app, None);
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            start,
            review,
            folders,
            made_by,
            find,
            scan,
            stop,
            show,
            save_settings,
            check,
            clear,
            stop_clearing,
            close_dialog,
            leftovers,
            settle,
            choose_drive,
            start_with_windows,
            project_page,
            look_for_update,
            install_update,
            cancel_update,
            put_off_update
        ])
        .setup(move |tauri| {
            let handle = tauri.handle();
            let clearing = Clearing::new(&data);
            if !clearing.practice {
                let (handle, data) = (handle.clone(), data.clone());
                thread::spawn(move || update::tidy(&handle, &data, &env::temp_dir()));
            }
            tauri.manage(App::new(data, clearing, settings.clone()));
            if settings.tray {
                tray::set(handle, true)?;
            }
            if !hidden {
                open_window(handle)?;
            }
            tray::watch(handle.clone());
            Ok(())
        })
        .build(tauri::generate_context!());
    let Ok(tauri) = built else {
        return ExitCode::FAILURE;
    };
    tauri.run(|handle, event| {
        // Without a code, it is only the last window that closed.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
            if !handle.state::<App>().settings().tray {
                quit(handle);
            }
        }
    });
    ExitCode::SUCCESS
}

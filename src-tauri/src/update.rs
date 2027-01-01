//! Asks GitHub for a newer DiskPier, and installs it when the person says so. This is the
//! only part of DiskPier that goes online. `offers.rs` keeps track of who agreed to what.

use std::{
    env, fmt, fs, io,
    path::Path,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use tauri::{
    AppHandle, Manager, Runtime, async_runtime, async_runtime::block_on, http::header::USER_AGENT,
    ipc::Channel,
};
use tauri_plugin_updater::{Error, Update, Updater, UpdaterExt};

use crate::{
    Answer, App, PROJECT, WINDOW, now,
    offers::{CLOSED, Job, Offers, Stage, View},
    remember_size,
    settings::Settings,
    tray,
};
use diskpier_core::space;

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// Updating a program on a full drive can leave neither the old one nor the new one.
const ROOM: u64 = 200_000_000;

pub type Found = Offers<Update>;

/// What GitHub may send. `tools/check-release.mjs` refuses to release anything bigger.
#[derive(Clone, Copy)]
struct Limits {
    /// Bytes of `latest.json`, and of the installer. Each has to be smaller than this.
    manifest: u64,
    installer: u64,
    /// For all of `latest.json`.
    answer: Duration,
    /// Without a single byte of the installer.
    silence: Duration,
    /// For all of the installer.
    download: Duration,
}

const LIMITS: Limits = Limits {
    manifest: 64_000,
    installer: 64_000_000,
    answer: Duration::from_secs(20),
    silence: Duration::from_secs(30),
    download: Duration::from_secs(1800),
};

#[derive(Debug, PartialEq, Clone, Copy)]
enum Problem {
    NoRelease,
    Unreachable,
    /// An answer that is no release, or one from somewhere else.
    Odd,
    TooBig,
    /// The download ended too early, or went silent.
    Cut,
    /// Not signed with DiskPier's key, or signed as another version.
    Unsigned,
    Stopped,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::NoRelease => "GitHub has no release of DiskPier to compare with.",
            Self::Unreachable => "Couldn't reach GitHub. Try again later.",
            Self::Odd => "GitHub's answer about updates didn't make sense.",
            Self::TooBig => "GitHub sent far more than an update of DiskPier can be.",
            Self::Cut => "Couldn't download the update. Try again later.",
            Self::Unsigned => {
                "The download doesn't carry DiskPier's signature, so it was not installed."
            }
            Self::Stopped => CLOSED,
        })
    }
}

/// Where to read what is new in the version on offer.
pub fn notes(found: &Found) -> Option<String> {
    // The library only accepts a real version number, so nothing else gets in here.
    (found.version()).map(|v| format!("{PROJECT}/releases/tag/v{v}"))
}

/// Whether it's time for a check that nobody asked for.
fn is_due(settings: &Settings, now: i64) -> bool {
    // A time in the future means the clock was wrong back then.
    let recent = |at| (0..DAY).contains(&(now - at));
    settings.updates && !settings.looked.is_some_and(recent)
}

/// The only address an installer may come from.
fn installer(endpoint: &str, name: &str, version: &str) -> Option<String> {
    let releases = endpoint.strip_suffix("/latest/download/latest.json")?;
    Some(format!(
        "{releases}/download/v{version}/{name}_{version}_x64-setup.exe"
    ))
}

fn option<'a, R: Runtime>(handle: &'a AppHandle<R>, name: &str) -> Option<&'a Value> {
    handle.config().plugins.0.get("updater")?.get(name)
}

fn endpoint<R: Runtime>(handle: &AppHandle<R>) -> Option<&str> {
    option(handle, "endpoints")?.get(0)?.as_str()
}

/// Without a key, no installer could ever be accepted, so none is offered. That is so for
/// every build that isn't a release.
pub fn is_possible<R: Runtime>(handle: &AppHandle<R>) -> bool {
    option(handle, "pubkey").is_some_and(|k| k.as_str().is_some_and(|k| !k.is_empty()))
}

fn agent<R: Runtime>(handle: &AppHandle<R>) -> String {
    format!("DiskPier/{}", handle.package_info().version)
}

/// Reads `latest.json` and no more of it than the limit.
async fn read(address: &str, agent: &str, limits: Limits) -> Result<Value, Problem> {
    let client = reqwest::Client::builder()
        .timeout(limits.answer)
        // Redirects can't leave HTTPS either.
        .https_only(address.starts_with("https:"))
        .build();
    let client = client.map_err(|_| Problem::Unreachable)?;
    let request = client.get(address).header(USER_AGENT, agent);
    let mut answer = request.send().await.map_err(|_| Problem::Unreachable)?;
    if answer.status() == 404 {
        return Err(Problem::NoRelease);
    }
    if answer.status() != 200 {
        return Err(Problem::Unreachable);
    }
    if answer
        .content_length()
        .is_some_and(|n| n >= limits.manifest)
    {
        return Err(Problem::TooBig);
    }
    let mut text = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(|_| Problem::Unreachable)? {
        if (text.len() + part.len()) as u64 >= limits.manifest {
            return Err(Problem::TooBig);
        }
        text.extend(part);
    }
    serde_json::from_slice(&text).map_err(|_| Problem::Odd)
}

fn updater<R: Runtime>(handle: &AppHandle<R>, secure: bool) -> Result<Updater, Error> {
    let leaving = handle.clone();
    handle
        .updater_builder()
        .header(USER_AGENT, agent(handle))?
        .configure_client(move |client| client.https_only(secure))
        // It would start again the way it was started now, which can be without a window.
        .restart_after_install(false)
        .installer_arg("/R")
        // Windows would go on showing the icon of a program that is gone.
        .on_before_exit(move || tray::hide(&leaving))
        .build()
}

/// The newer version, if there is one. Takes as long as GitHub does.
fn newest<R: Runtime>(handle: &AppHandle<R>, limits: Limits) -> Result<Option<Update>, Problem> {
    let from = endpoint(handle).ok_or(Problem::Odd)?;
    let release = block_on(read(from, &agent(handle), limits))?;
    let secure = from.starts_with("https:");
    let found = updater(handle, secure).and_then(|u| u.restore_update(release));
    let Some(mut update) = found.map_err(|_| Problem::Odd)? else {
        return Ok(None);
    };
    let only = installer(from, &handle.package_info().name, &update.version);
    if only.as_deref() != Some(update.download_url.as_str()) {
        return Err(Problem::Odd);
    }
    update.timeout = Some(limits.download);
    Ok(Some(update))
}

/// Downloads an installer and checks who signed it. `is_over` can stop it at any moment.
/// `tell` gets how much is there, in percent if that is known.
fn fetch(
    update: &Update,
    limits: Limits,
    is_over: impl Fn() -> bool,
    tell: impl Fn(Option<u8>),
) -> Result<Vec<u8>, Problem> {
    enum News {
        Part(u64, Option<u64>),
        Done(Result<Vec<u8>, Error>),
    }
    let (send, news) = mpsc::channel();
    let (parts, update) = (send.clone(), update.clone());
    let task = async_runtime::spawn(async move {
        let part = |n: usize, all| drop(parts.send(News::Part(n as u64, all)));
        let done = update.download(part, || {}).await;
        let _ = send.send(News::Done(done));
    });
    let (mut got, mut heard) = (0, Instant::now());
    let done = loop {
        if is_over() {
            break Err(Problem::Stopped);
        }
        match news.recv_timeout(Duration::from_millis(100)) {
            Ok(News::Part(n, all)) => {
                got += n;
                heard = Instant::now();
                if got.max(all.unwrap_or(0)) >= limits.installer {
                    break Err(Problem::TooBig);
                }
                let percent = |all: u64| (got * 100 / all.max(1)).min(100) as u8;
                tell(all.map(percent));
            }
            Ok(News::Done(done)) => {
                break done.map_err(|e| match e {
                    Error::Reqwest(_) | Error::Network(_) => Problem::Cut,
                    _ => Problem::Unsigned,
                });
            }
            Err(RecvTimeoutError::Timeout) if heard.elapsed() < limits.silence => {}
            Err(_) => break Err(Problem::Cut),
        }
    };
    // Ends the connection too, if there still is one.
    task.abort();
    done
}

/// How a check ended, if nothing went wrong.
#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Ended {
    /// It wasn't time for one, or another one is under way.
    Skipped,
    Newest,
    Newer,
}

/// Why an update wasn't installed, and what the page shows now.
#[derive(Serialize)]
pub struct Stopped {
    problem: String,
    update: View,
}

#[derive(Serialize)]
pub struct Looked {
    ended: Ended,
    update: View,
}

/// Looks for a newer version. `asked` is whether the person wants to know now.
pub fn look<R: Runtime>(handle: &AppHandle<R>, asked: bool) -> Answer<Looked> {
    let app = handle.state::<App>();
    let ended = look_within(handle, &app, asked, LIMITS)?;
    let update = app.update.view();
    Ok(Looked { ended, update })
}

fn look_within<R: Runtime>(
    handle: &AppHandle<R>,
    app: &App,
    asked: bool,
    limits: Limits,
) -> Answer<Ended> {
    let why_not = if app.clearing.practice {
        Some("Practice mode never goes online.")
    } else if !is_possible(handle) {
        Some("This build of DiskPier can't update itself.")
    } else {
        None
    };
    match why_not {
        Some(why) if asked => return Err(why.into()),
        Some(_) => return Ok(Ended::Skipped),
        None => {}
    }
    let Some(check) = app.update.ask(asked) else {
        return Ok(Ended::Skipped);
    };
    if !asked && !is_due(&app.settings(), now()) {
        return Ok(Ended::Skipped);
    }
    // Noted before it goes online, so that whatever happens, nobody asks again and again.
    // If it fails, the next one may come after an hour.
    let note = |at| {
        app.set(|old| Settings {
            looked: Some(at),
            ..old.clone()
        })
    };
    let noted = note(now() - DAY + HOUR);
    if !asked {
        noted?;
    }
    let found = newest(handle, limits).map_err(|e| e.to_string())?;
    // It only means that the next check comes sooner.
    let _ = note(now());
    if !asked && !app.settings().updates {
        // Turned off in the meantime.
        return Ok(Ended::Skipped);
    }
    let newer = found.is_some();
    check.answer(found.map(|u| (u.version.clone(), u)));
    // Another check may know better by now, and the page shows what that one found.
    Ok(match newer && app.update.version().is_some() {
        true => Ended::Newer,
        false => Ended::Newest,
    })
}

/// Waits until nothing else is going on. Clearing, checking and putting back are never
/// interrupted, however long they take, and neither is somebody who is reading a preview or how
/// a clearing went.
/// A scan can be done again, so it is stopped.
fn take_turn<'a, T: Clone>(
    app: &'a App,
    job: &Job<T>,
    tell: impl Fn(),
) -> Result<std::sync::MutexGuard<'a, ()>, Problem> {
    loop {
        let busy = app.clearing.is_read();
        // A scan that a later window started is none of its business.
        if !job.while_on(|| {
            if !busy {
                app.running.stop();
            }
        }) {
            return Err(Problem::Stopped);
        }
        // A check could have begun and ended between these, and somebody reads it now.
        if !busy
            && let Some(alone) = app.try_alone()
            && !app.clearing.is_read()
        {
            return Ok(alone);
        }
        if job.set(Stage::Waiting, None) {
            tell();
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Downloads what the person agreed to in `window` and starts its installer. DiskPier ends
/// then, so this only returns if something went wrong.
pub fn install(handle: &AppHandle, window: u64, offer: u64, progress: &Channel<View>) -> Stopped {
    let done = try_to(handle, window, offer, progress);
    Stopped {
        problem: done.err().unwrap_or_default(),
        update: handle.state::<App>().update.view(),
    }
}

fn try_to(handle: &AppHandle, window: u64, offer: u64, progress: &Channel<View>) -> Answer<()> {
    let app = handle.state::<App>();
    let job = app.update.begin(window, offer)?;
    let tell = || drop(progress.send(app.update.view()));
    tell();
    let system = format!("{}:\\", crate::scanning::system_drive());
    if space(Path::new(&system)).is_ok_and(|s| s.free < ROOM) {
        return Err(format!(
            "There isn't enough free space on {system} to update safely. It takes 200 MB."
        ));
    }
    let launch = |bytes: &[u8]| {
        if let Some(window) = handle.get_webview_window(WINDOW) {
            remember_size(&app, &window);
        }
        job.what.install(bytes).inspect_err(|_| {
            // The icon goes right before the installer starts.
            let _ = tray::set(handle, app.settings().tray);
        })
    };
    carry_out(&app, &job, LIMITS, tell, launch)
}

/// Everything between the click and the installer. `launch` is the last step, and nothing
/// that failed a check ever gets there.
fn carry_out(
    app: &App,
    job: &Job<Update>,
    limits: Limits,
    tell: impl Fn(),
    launch: impl FnOnce(&[u8]) -> Result<(), Error>,
) -> Answer<()> {
    let percent = |percent| {
        if job.set(Stage::Downloading, percent) {
            tell();
        }
    };
    let bytes = fetch(&job.what, limits, || job.is_over(), percent).map_err(|e| e.to_string())?;
    let _alone = take_turn(app, job, &tell).map_err(|e| e.to_string())?;
    if !job.may_start() {
        return Err(CLOSED.into());
    }
    tell();
    launch(&bytes).map_err(|e| format!("Couldn't start the installer: {e}"))
}

/// An installer stays in the temporary folder, because it still runs when DiskPier ends.
/// This removes the ones from earlier updates.
pub fn tidy(name: &str) {
    let name = name.to_owned();
    thread::spawn(move || tidy_in(&env::temp_dir(), &name));
}

fn tidy_in(temp: &Path, name: &str) -> io::Result<()> {
    for folder in fs::read_dir(temp)?.flatten() {
        let full = folder.file_name().to_string_lossy().into_owned();
        let version = full
            .strip_prefix(&format!("{name}-"))
            .and_then(|rest| rest.split_once("-updater-"));
        let is_folder = folder.file_type().is_ok_and(|t| t.is_dir());
        if let Some((version, _)) = version.filter(|_| is_folder) {
            let setup = format!("{name}-{version}-installer.exe");
            // Only the one file it has to hold. With anything else in it, the folder stays.
            let _ = fs::remove_file(folder.path().join(setup));
            let _ = fs::remove_dir(folder.path());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

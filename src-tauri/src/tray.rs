//! The icon by the clock, and what DiskPier does while only that is there.

use std::{
    thread,
    time::{Duration, Instant},
};

use tauri::{
    AppHandle, Manager, Runtime,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::{App, WINDOW, limits, open_at, taskbar, toast};
use diskpier_core::{on_battery, space};

const ID: &str = "diskpier";
const EVERY: Duration = Duration::from_secs(600);
/// How long to wait after a daily scan that failed.
const PAUSE: Duration = Duration::from_secs(6 * 3600);

/// Adds the icon, or takes it away.
pub fn set(app: &AppHandle, on: bool) -> tauri::Result<()> {
    if !on {
        app.remove_tray_by_id(ID);
        return Ok(());
    }
    if app.tray_by_id(ID).is_some() {
        return Ok(());
    }
    let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open DiskPier")?,
            &item("limits", "Limits")?,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit")?,
        ],
    )?;
    TrayIconBuilder::with_id(ID)
        .icon(taskbar::icon())
        .tooltip("DiskPier")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => open_at(app, None),
            "limits" => open_at(app, Some("limits")),
            "quit" => crate::quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_at(tray.app_handle(), None);
            }
        })
        .build(app)?;
    Ok(())
}

/// Takes the icon away at once. Nothing else of it changes.
pub fn hide<R: Runtime>(app: &AppHandle<R>) {
    app.remove_tray_by_id(ID);
}

/// Looks at the free space now and then, and scans once a day if asked to.
pub fn watch(app: AppHandle) {
    taskbar::follow(app.clone(), ID);
    thread::spawn(move || {
        let mut failed = None;
        loop {
            look(&app, &mut failed);
            thread::sleep(EVERY);
        }
    });
}

/// `failed` is when a daily scan last went wrong. On a full drive, it would otherwise
/// go wrong again every few minutes.
fn look(handle: &AppHandle, failed: &mut Option<Instant>) {
    let app = handle.state::<App>();
    let settings = app.settings();
    if !settings.tray {
        return;
    }
    let drive = app.drive();
    let Ok(now) = space(format!("{drive}:\\").as_ref()) else {
        return;
    };
    if let Some(tray) = handle.tray_by_id(ID) {
        let free = now.free >> 30;
        let _ = tray.set_tooltip(Some(format!("DiskPier: {free} GB free on {drive}:")));
    }
    let mut scanned = false;
    let rested = failed.is_none_or(|at| at.elapsed() >= PAUSE);
    if settings.daily_scan && rested && app.is_day_old() && !on_battery() {
        match crate::scan_quietly(handle) {
            Ok(done) => scanned = done,
            Err(_) => *failed = Some(Instant::now()),
        }
    }
    tell(handle, now.free, scanned);
    if scanned {
        app.forget();
    }
}

/// Shows what is news. With the window open, its own page shows it instead.
pub fn tell(handle: &AppHandle, free: u64, scanned: bool) {
    let app = handle.state::<App>();
    let settings = app.settings();
    // The window and the daily look can both get here.
    let _one = app.telling.lock().unwrap();
    let mut told = limits::told(&app.data);
    let before = told.clone();
    let news = {
        let results = app.results.read().unwrap();
        let projects = results.as_ref().filter(|_| scanned);
        let projects = projects.map(|r| r.rebuildable());
        limits::news(&settings, app.drive(), free, projects, &mut told)
    };
    if told != before {
        // At worst something is told twice, so a failure isn't worth a message.
        let _ = limits::save_told(&app.data, &told);
    }
    if settings.tray && handle.get_webview_window(WINDOW).is_none() {
        for alert in &news {
            toast::show(handle, &app.data, alert);
        }
    }
}

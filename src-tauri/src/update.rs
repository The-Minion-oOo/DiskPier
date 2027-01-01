//! Asks GitHub for a newer DiskPier, and installs it when the person says so. This is the
//! only part of DiskPier that goes online.

use std::{sync::Mutex, time::Duration};

use tauri::{AppHandle, Manager, async_runtime::block_on, http::header::USER_AGENT};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

use crate::{Answer, App, PROJECT, WINDOW, now, remember_size, settings::Settings};

const DAY: i64 = 86_400;

/// The newer version that the last check found.
#[derive(Default)]
pub struct Found(Mutex<Option<Update>>);

impl Found {
    /// Where to read what is new in it.
    pub fn notes(&self) -> Option<String> {
        let found = self.0.lock().unwrap();
        // The library only accepts a real version number, so nothing else gets in here.
        found
            .as_ref()
            .map(|u| format!("{PROJECT}/releases/tag/v{}", u.version))
    }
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

/// The newer version, if there is one. Takes as long as GitHub does.
pub fn look(handle: &AppHandle, asked: bool) -> Answer<Option<String>> {
    let app = handle.state::<App>();
    if !asked {
        if app.clearing.practice || !is_due(&app.settings(), now()) {
            return Ok(None);
        }
        // Without a note of it, every start would ask again.
        app.set(|old| Settings {
            looked: Some(now()),
            ..old.clone()
        })?;
    }
    let config = handle.config().plugins.0.get("updater");
    let endpoint = config.and_then(|c| c["endpoints"][0].as_str());
    let package = handle.package_info();
    let leaving = handle.clone();
    let found = handle
        .updater_builder()
        .header(USER_AGENT, format!("DiskPier/{}", package.version))
        .and_then(|builder| {
            builder
                .timeout(Duration::from_secs(20))
                // It would start again the way it was started now, which can be without a
                // window.
                .restart_after_install(false)
                .installer_arg("/R")
                .on_before_exit(move || leaving.cleanup_before_exit())
                .build()
        })
        .and_then(|updater| block_on(updater.check()));
    let mut found = match found {
        Ok(found) => found,
        Err(Error::ReleaseNotFound) => {
            return Err("GitHub has no release of DiskPier to compare with.".into());
        }
        Err(Error::Reqwest(_)) => {
            return Err("Couldn't reach GitHub. Try again later.".into());
        }
        Err(_) => return Err("GitHub's answer about updates didn't make sense.".into()),
    };
    if let Some(update) = &mut found {
        let from = endpoint.and_then(|e| installer(e, &package.name, &update.version));
        if from.as_deref() != Some(update.download_url.as_str()) {
            return Err("GitHub's answer about updates didn't make sense.".into());
        }
        update.timeout = Some(Duration::from_secs(300));
    }
    let version = found.as_ref().map(|u| u.version.clone());
    *app.update.0.lock().unwrap() = found;
    Ok(version)
}

/// Downloads the version that [`look`] found, checks who signed it and starts its
/// installer. DiskPier ends then, so this only returns if something went wrong.
pub fn install(handle: &AppHandle) -> Answer<()> {
    let app = handle.state::<App>();
    let update = app.update.0.lock().unwrap().clone();
    let update = update.ok_or("Check for updates first.")?;
    let bytes = block_on(update.download(|_, _| {}, || {})).map_err(|e| match e {
        Error::Reqwest(_) | Error::Network(_) => "Couldn't download the update. Try again later.",
        _ => "The download doesn't carry DiskPier's signature, so it was not installed.",
    })?;
    // Files that are being moved or deleted come first. A scan can be done again.
    app.running.stop();
    let _alone = app.alone()?;
    let Some(window) = handle.get_webview_window(WINDOW) else {
        return Err("The window was closed.".into());
    };
    remember_size(&app, &window);
    update
        .install(bytes)
        .map_err(|e| format!("Couldn't start the installer: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_a_day_and_only_if_it_may() {
        let at = 1_800_000_000;
        let with = |updates, looked| Settings {
            updates,
            looked,
            ..Settings::default()
        };
        assert!(is_due(&Settings::default(), at));
        assert!(!is_due(&with(true, Some(at - DAY + 1)), at));
        assert!(is_due(&with(true, Some(at - DAY)), at));
        assert!(is_due(&with(true, Some(at + 60)), at));
        assert!(!is_due(&with(false, None), at));
        assert!(!is_due(&with(false, Some(0)), at));
    }

    #[test]
    fn installers_come_from_this_project_only() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = &config["plugins"]["updater"];
        let endpoint = updater["endpoints"][0].as_str().unwrap();
        assert_eq!(
            installer(endpoint, "DiskPier", "1.2.3").unwrap(),
            format!("{PROJECT}/releases/download/v1.2.3/DiskPier_1.2.3_x64-setup.exe")
        );
        assert_eq!(updater["endpoints"].as_array().unwrap().len(), 1);
        // An older installer can't pass for a newer one.
        assert_eq!(updater["requireSignedVersion"], true);
        assert!(installer("https://example.com/other.json", "DiskPier", "1.2.3").is_none());
    }
}

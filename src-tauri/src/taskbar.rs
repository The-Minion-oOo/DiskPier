//! The icon by the clock has one color, so it follows the light or dark taskbar.

use std::{io, thread};

use tauri::{AppHandle, image::Image};
use windows::Win32::System::Registry::{HKEY, REG_NOTIFY_CHANGE_LAST_SET, RegNotifyChangeKeyValue};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

fn key() -> io::Result<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY)
}

/// Windows leaves the value out until someone changes it, and the taskbar is dark then.
fn is_light(key: &RegKey) -> bool {
    key.get_value("SystemUsesLightTheme")
        .is_ok_and(|v: u32| v == 1)
}

fn drawing(light: bool) -> Image<'static> {
    if light {
        tauri::include_image!("icons/tray-light.png")
    } else {
        tauri::include_image!("icons/tray-dark.png")
    }
}

/// The drawing for the taskbar as it is now.
pub fn icon() -> Image<'static> {
    drawing(key().is_ok_and(|k| is_light(&k)))
}

/// Sleeps until a value in this key changes.
fn wait(key: &RegKey) -> bool {
    // SAFETY: `key` stays open during the call, and without an event it returns only
    // after a change or an error.
    let done = unsafe {
        RegNotifyChangeKeyValue(
            HKEY(key.raw_handle() as _),
            false,
            REG_NOTIFY_CHANGE_LAST_SET,
            None,
            false,
        )
    };
    done.is_ok()
}

/// Swaps the icon with this ID when the taskbar turns light or dark.
pub fn follow(app: AppHandle, id: &'static str) {
    thread::spawn(move || {
        let Ok(key) = key() else { return };
        let mut light = is_light(&key);
        while wait(&key) {
            let now = is_light(&key);
            if now == light {
                continue;
            }
            light = now;
            if let Some(tray) = app.tray_by_id(id) {
                let _ = tray.set_icon(Some(drawing(light)));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_taskbar_has_its_own_drawing() {
        let (light, dark) = (drawing(true), drawing(false));
        assert_eq!((light.width(), light.height()), (32, 32));
        assert_eq!((dark.width(), dark.height()), (32, 32));
        assert_ne!(light.rgba(), dark.rgba());
    }

    #[test]
    fn a_change_ends_the_wait() {
        let path = format!(r"Software\DiskPier test {}", std::process::id());
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = user.create_subkey(&path).unwrap();
        assert!(!is_light(&key));
        let waiting = {
            let key = user.open_subkey(&path).unwrap();
            thread::spawn(move || wait(&key) && is_light(&key))
        };
        thread::sleep(std::time::Duration::from_millis(300));
        assert!(!waiting.is_finished());
        key.set_value("SystemUsesLightTheme", &1u32).unwrap();
        assert!(waiting.join().unwrap());
        user.delete_subkey(&path).unwrap();
    }
}

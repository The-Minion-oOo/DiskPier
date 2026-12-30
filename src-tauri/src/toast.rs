//! Windows notifications. They stay on this PC.

use std::{fs, io, path::Path};

use tauri::AppHandle;
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    core::HSTRING,
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::limits::Alert;

const ICON: &[u8] = include_bytes!("../icons/128x128.png");

/// Windows shows a name and a picture only for programs it knows.
fn introduce(id: &str, data: &Path) -> io::Result<()> {
    let icon = data.join("icon.png");
    fs::write(&icon, ICON)?;
    let path = format!(r"Software\Classes\AppUserModelId\{id}");
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(path)?;
    key.set_value("DisplayName", &"DiskPier")?;
    key.set_value("IconUri", &icon.as_os_str())
}

fn build(alert: &Alert) -> windows::core::Result<XmlDocument> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(
        r#"<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>"#,
    ))?;
    // Names of projects go in as text, so nothing in them can become markup.
    let lines = document.GetElementsByTagName(&HSTRING::from("text"))?;
    for (n, text) in [&alert.title, &alert.text].into_iter().enumerate() {
        let clean: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
        lines.Item(n as u32)?.SetInnerText(&HSTRING::from(clean))?;
    }
    Ok(document)
}

pub fn show(app: &AppHandle, data: &Path, alert: &Alert) {
    let id = &app.config().identifier;
    let send = || -> windows::core::Result<()> {
        let toast = ToastNotification::CreateToastNotification(&build(alert)?)?;
        let app = app.clone();
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            crate::open_at(&app, Some("limits"));
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))?.Show(&toast)
    };
    // Nothing useful can be done if Windows shows no notifications. The Limits page
    // says the same.
    let _ = introduce(id, data);
    let _ = send();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_text() {
        let alert = Alert {
            title: "<b>&\"app\u{7}".into(),
            text: "x".repeat(500),
        };
        let xml = build(&alert).unwrap().GetXml().unwrap().to_string_lossy();
        assert!(xml.contains("&lt;b&gt;&amp;"), "{xml}");
        assert!(!xml.contains('\u{7}') && xml.len() < 500);
    }
}

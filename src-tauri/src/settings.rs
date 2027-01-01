use std::{collections::BTreeMap, fs, io, path::Path};

use diskpier_core::{
    DAYS,
    save::{patient, save},
};
use serde::{Deserialize, Serialize};
use tauri::Theme;

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    #[default]
    Auto,
    Light,
    Dark,
}

impl Look {
    /// `None` follows Windows.
    pub fn theme(self) -> Option<Theme> {
        match self {
            Self::Auto => None,
            Self::Light => Some(Theme::Light),
            Self::Dark => Some(Theme::Dark),
        }
    }
}

/// A size to hear about, in GB. It is kept while it is turned off.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Limit {
    pub gb: u32,
    pub on: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: Look,
    pub scan_on_open: bool,
    /// Stay by the clock after the window is closed.
    pub tray: bool,
    /// Scan once a day while only the tray icon is there.
    pub daily_scan: bool,
    /// Ask GitHub for a newer version when the window opens, at most once a day.
    pub updates: bool,
    /// When it last did, in seconds since 1970.
    pub looked: Option<i64>,
    /// Which period the first page compares: today, the last scan, this week or `days`.
    pub period: u8,
    /// The person's own number of days.
    pub days: u8,
    /// Tell when the drive has less free space than this.
    pub free: Limit,
    /// Tell when a project's rebuildable files take more than this.
    pub projects: BTreeMap<String, Limit>,
    /// The drive to look at. `None` is the one Windows is on.
    pub drive: Option<char>,
    /// Width, height, and whether the window was maximized.
    pub window: Option<(f64, f64, bool)>,
    /// There is a file, and Windows didn't let DiskPier read it. These must not replace it.
    #[serde(skip)]
    pub unread: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Look::Auto,
            scan_on_open: true,
            tray: false,
            daily_scan: false,
            updates: true,
            looked: None,
            period: 2,
            days: 30,
            free: Limit { gb: 50, on: false },
            projects: BTreeMap::new(),
            drive: None,
            window: None,
            unread: false,
        }
    }
}

const FILE: &str = "settings.json";
const DAMAGED: &str = "settings-damaged.json";
/// A limit of 100 TB is as good as none.
const MOST: u32 = 100_000;

impl Settings {
    /// A missing or damaged file gives the usual settings. A damaged one gets another name
    /// first, because the next change would replace it.
    pub fn load(data: &Path) -> Self {
        let file = data.join(FILE);
        let text = match patient(|| fs::read(&file)) {
            Ok(text) => text,
            Err(e) => {
                return Self {
                    unread: e.kind() != io::ErrorKind::NotFound,
                    ..Self::default()
                };
            }
        };
        serde_json::from_slice::<Self>(&text)
            .unwrap_or_else(|_| {
                let _ = fs::rename(&file, data.join(DAMAGED));
                Self::default()
            })
            .tidy()
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        if self.unread {
            return Err(io::Error::other(
                "Windows didn't let DiskPier read them when it started. Quit it and open it again.",
            ));
        }
        fs::create_dir_all(data)?;
        save(&data.join(FILE), &data.join("settings.tmp"), |out| {
            serde_json::to_writer_pretty(out, self).map_err(io::Error::from)
        })
    }

    /// What the page asked for. It has no say in the drive, the window's size and the time
    /// of the last check.
    pub fn changed(&self, asked: Self) -> Self {
        Self {
            drive: self.drive,
            window: self.window,
            looked: self.looked,
            unread: self.unread,
            ..asked
        }
        .tidy()
    }

    pub fn tidy(mut self) -> Self {
        self.period = self.period.min(3);
        self.days = self.days.clamp(2, DAYS as u8);
        self.free.gb = self.free.gb.clamp(1, MOST);
        for limit in self.projects.values_mut() {
            limit.gb = limit.gb.clamp(1, MOST);
        }
        self.projects.retain(|name, _| name.len() <= 300);
        while self.projects.len() > 500 {
            self.projects.pop_last();
        }
        self.drive = self.drive.filter(char::is_ascii_uppercase);
        self.window = self
            .window
            .filter(|(w, h, _)| (360.0..20_000.0).contains(w) && (420.0..20_000.0).contains(h));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn keeps_what_the_page_may_not_change_and_corrects_the_rest() {
        let mine = Settings {
            drive: Some('D'),
            window: Some((900.0, 700.0, true)),
            looked: Some(7),
            ..Settings::default()
        };
        let mut asked = Settings {
            drive: Some('Z'),
            window: None,
            looked: None,
            tray: true,
            ..Settings::default()
        };
        asked.free.gb = 0;
        (asked.period, asked.days) = (9, 255);
        asked.projects.insert("x".repeat(301), asked.free);
        asked.projects.insert(
            "app".into(),
            Limit {
                gb: u32::MAX,
                on: true,
            },
        );
        let now = mine.changed(asked);
        assert_eq!(
            (now.drive, now.window, now.looked),
            (mine.drive, mine.window, mine.looked)
        );
        assert!(now.tray);
        assert_eq!(now.free.gb, 1);
        assert_eq!((now.period, now.days), (3, 182));
        assert_eq!(now.projects.len(), 1);
        assert_eq!(now.projects["app"].gb, MOST);
    }

    #[test]
    fn reads_older_and_damaged_files() {
        let old = r#"{"theme":"dark","scanOnOpen":false}"#;
        let old: Settings = serde_json::from_str(old).unwrap();
        assert!(old.theme == Look::Dark && !old.scan_on_open && !old.tray);
        assert!(old.updates && old.looked.is_none());
        assert_eq!((old.period, old.days), (2, 30));
        let odd = r#"{"drive":"/","window":[1,1,false]}"#;
        let odd = serde_json::from_str::<Settings>(odd).unwrap().tidy();
        assert_eq!(odd, Settings::default());
        let none = Settings::load(Path::new(r"C:\there is nothing here"));
        assert_eq!(none, Settings::default());
    }

    #[test]
    fn a_failure_keeps_the_settings_from_before() {
        let data = std::env::temp_dir().join(format!("diskpier-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let mine = Settings {
            days: 90,
            ..Settings::default()
        };
        mine.save(&data).unwrap();
        // The draft can't be made, as on a drive that is full.
        fs::create_dir(data.join("settings.tmp")).unwrap();
        assert!(Settings::default().save(&data).is_err());
        assert_eq!(Settings::load(&data), mine);
        fs::remove_dir(data.join("settings.tmp")).unwrap();
        // Half a file, from before they were saved this way.
        fs::write(data.join(FILE), "{\"days\":").unwrap();
        assert_eq!(Settings::load(&data), Settings::default());
        assert_eq!(fs::read(data.join(DAMAGED)).unwrap(), b"{\"days\":");
        mine.save(&data).unwrap();
        assert_eq!(Settings::load(&data), mine);
        // Something else has the file to itself. What is in it must not be lost.
        let mut alone = fs::File::options();
        let alone = alone.read(true).share_mode(0);
        let open = alone.open(data.join(FILE)).unwrap();
        let usual = Settings::load(&data);
        assert!(usual.unread && !usual.tray);
        drop(open);
        assert!(usual.save(&data).is_err());
        assert!(usual.changed(Settings::default()).save(&data).is_err());
        assert_eq!(Settings::load(&data), mine);
        fs::remove_dir_all(data).unwrap();
    }
}

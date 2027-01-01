use std::{collections::BTreeMap, fs, io, path::Path};

use diskpier_core::DAYS;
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
        }
    }
}

const FILE: &str = "settings.json";
/// A limit of 100 TB is as good as none.
const MOST: u32 = 100_000;

impl Settings {
    /// A missing or damaged file gives the usual settings.
    pub fn load(data: &Path) -> Self {
        let text = fs::read_to_string(data.join(FILE)).unwrap_or_default();
        serde_json::from_str::<Self>(&text)
            .unwrap_or_default()
            .tidy()
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        fs::create_dir_all(data)?;
        let draft = data.join("settings.tmp");
        fs::write(&draft, serde_json::to_string_pretty(self)?)?;
        fs::rename(draft, data.join(FILE))
    }

    /// What the page asked for. It has no say in the drive, the window's size and the time
    /// of the last check.
    pub fn changed(&self, asked: Self) -> Self {
        Self {
            drive: self.drive,
            window: self.window,
            looked: self.looked,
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
}

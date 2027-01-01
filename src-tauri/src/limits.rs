//! Which limits are passed, and which of them are news.

use std::{collections::BTreeSet, fs, io, path::Path};

use diskpier_core::save::save;

use crate::settings::Settings;

/// As File Explorer and the rest of Windows count.
const GB: u64 = 1 << 30;
/// Holds the limits that were already told about, so each is told once.
const FILE: &str = "told.json";

#[derive(Debug, PartialEq)]
pub struct Alert {
    pub title: String,
    pub text: String,
}

fn size(bytes: u64) -> String {
    let gb = bytes as f64 / GB as f64;
    if gb >= 99.95 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

/// Limits that are passed now and weren't before. `told` is brought up to date.
/// `projects` has the rebuildable bytes of each project, or is `None` when only the
/// free space was looked at.
pub fn news<'a>(
    settings: &Settings,
    drive: char,
    free: u64,
    projects: Option<impl Iterator<Item = (&'a str, u64)>>,
    told: &mut BTreeSet<String>,
) -> Vec<Alert> {
    let mut out = Vec::new();
    // Two drives can have the same project, and each has its own free space.
    let (low, project) = (format!("{drive}:free"), format!("{drive}:project:"));
    let least = u64::from(settings.free.gb) * GB;
    if settings.free.on && free < least {
        if told.insert(low) {
            out.push(Alert {
                title: format!("{drive}: is running low"),
                text: format!(
                    "{} free. You asked to hear below {} GB.",
                    size(free),
                    settings.free.gb
                ),
            });
        }
    } else if !settings.free.on || free > least + least / 20 {
        // A little more room is needed first, or it would tell again and again.
        told.remove(&low);
    }
    let Some(projects) = projects else {
        return out;
    };
    let mut over = BTreeSet::new();
    for (name, bytes) in projects {
        let Some(limit) = settings.projects.get(name).filter(|l| l.on) else {
            continue;
        };
        if bytes <= u64::from(limit.gb) * GB {
            continue;
        }
        let key = format!("{project}{name}");
        if told.insert(key.clone()) {
            out.push(Alert {
                title: format!("{name} passed {} GB", limit.gb),
                text: format!("Its rebuildable files now take {}.", size(bytes)),
            });
        }
        over.insert(key);
    }
    told.retain(|key| !key.starts_with(&project) || over.contains(key));
    out
}

pub fn told(data: &Path) -> BTreeSet<String> {
    let text = fs::read_to_string(data.join(FILE)).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_told(data: &Path, told: &BTreeSet<String>) -> io::Result<()> {
    save(&data.join(FILE), &data.join("told.tmp"), |out| {
        serde_json::to_writer(out, told).map_err(io::Error::from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Limit;

    const NONE: Option<std::iter::Empty<(&str, u64)>> = None;

    #[test]
    fn low_space_is_told_once_until_there_is_room_again() {
        let mut settings = Settings::default();
        let mut told = BTreeSet::new();
        assert!(news(&settings, 'C', GB, NONE, &mut told).is_empty());
        settings.free = Limit { gb: 100, on: true };
        let first = news(&settings, 'C', 41 * GB, NONE, &mut told);
        assert_eq!(first[0].title, "C: is running low");
        assert_eq!(
            first[0].text,
            "41.0 GB free. You asked to hear below 100 GB."
        );
        for free in [30, 101, 90] {
            assert!(news(&settings, 'C', free * GB, NONE, &mut told).is_empty());
        }
        assert!(news(&settings, 'C', 200 * GB, NONE, &mut told).is_empty());
        assert_eq!(news(&settings, 'C', 90 * GB, NONE, &mut told).len(), 1);
    }

    #[test]
    fn a_project_is_told_once_each_time_it_passes() {
        let mut settings = Settings::default();
        settings
            .projects
            .insert("app".into(), Limit { gb: 20, on: true });
        settings
            .projects
            .insert("off".into(), Limit { gb: 1, on: false });
        let mut told = BTreeSet::new();
        let mut look = |settings: &Settings, app: u64| {
            let all = [("app", app * GB), ("off", 50 * GB), ("none", 50 * GB)];
            news(settings, 'C', GB, Some(all.into_iter()), &mut told)
        };
        assert!(look(&settings, 20).is_empty());
        let first = look(&settings, 21);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].title, "app passed 20 GB");
        assert!(look(&settings, 30).is_empty());
        assert!(look(&settings, 3).is_empty());
        assert_eq!(look(&settings, 25).len(), 1);
        // Turned off and on again, it is news again.
        settings.projects.get_mut("app").unwrap().on = false;
        assert!(look(&settings, 25).is_empty());
        settings.projects.get_mut("app").unwrap().on = true;
        assert_eq!(look(&settings, 25).len(), 1);
    }

    #[test]
    fn each_drive_is_told_on_its_own() {
        let settings = Settings {
            free: Limit { gb: 100, on: true },
            projects: [("app".into(), Limit { gb: 1, on: true })].into(),
            ..Settings::default()
        };
        let mut told = BTreeSet::new();
        let mut look = |drive, app: u64| {
            let all = [("app", app * GB)].into_iter();
            news(&settings, drive, GB, Some(all), &mut told).len()
        };
        assert_eq!((look('C', 5), look('D', 5)), (2, 2));
        assert_eq!((look('C', 5), look('D', 0), look('C', 5)), (0, 0, 0));
    }

    #[test]
    fn what_was_told_survives_a_failure() {
        let data = std::env::temp_dir().join(format!("diskpier-told-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let all = BTreeSet::from(["C:free".to_owned()]);
        assert!(save_told(&data, &all).is_err(), "there is no folder");
        fs::create_dir(&data).unwrap();
        save_told(&data, &all).unwrap();
        assert_eq!(told(&data), all);
        // The draft can't be made, so the file stays as it was.
        fs::create_dir(data.join("told.tmp")).unwrap();
        assert!(save_told(&data, &BTreeSet::new()).is_err());
        assert_eq!(told(&data), all);
        fs::write(data.join(FILE), "[\"C:fr").unwrap();
        assert!(told(&data).is_empty());
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn looking_only_at_free_space_forgets_no_project() {
        let mut told = BTreeSet::from(["C:project:app".to_owned()]);
        news(&Settings::default(), 'C', GB, NONE, &mut told);
        assert_eq!(told.len(), 1);
    }
}

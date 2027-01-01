//! The installer of an update still runs when DiskPier ends, so it stays in the temporary
//! folder. DiskPier notes what it is about to put there, and later removes only that. The
//! name of a folder proves nothing, because anybody can make one with that name.

use std::{
    fs::{self, File, OpenOptions},
    hash::{DefaultHasher, Hasher},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use diskpier_core::save::save;
use serde::{Deserialize, Serialize};

/// An installer that DiskPier was about to start.
#[derive(Serialize, Deserialize)]
struct Setup {
    version: String,
    size: u64,
    hash: u64,
    /// In seconds since 1970.
    at: i64,
}

/// How long after the note its folder can have been made, in seconds.
const SOON: i64 = 600;

fn list(data: &Path) -> PathBuf {
    data.join("installers.json")
}

fn hash(bytes: &[u8]) -> u64 {
    let mut out = DefaultHasher::new();
    out.write(bytes);
    out.finish()
}

fn read(data: &Path) -> Vec<Setup> {
    let text = fs::read(list(data)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn write(data: &Path, all: &[Setup]) -> io::Result<()> {
    let file = list(data);
    save(&file, &file.with_extension("tmp"), |out| {
        serde_json::to_writer(out, all).map_err(io::Error::from)
    })
}

/// Right before an installer is put into the temporary folder and started.
pub fn note(data: &Path, version: &str, bytes: &[u8], at: i64) -> io::Result<()> {
    let mut all = read(data);
    all.push(Setup {
        version: version.to_owned(),
        size: bytes.len() as u64,
        hash: hash(bytes),
        at,
    });
    write(data, &all)
}

/// Removes the installers of earlier updates. Without a note, `temp` isn't even looked at.
pub fn tidy(temp: &Path, data: &Path, name: &str) -> io::Result<()> {
    let mut noted = read(data);
    if noted.is_empty() {
        return Ok(());
    }
    let folders: Vec<_> = fs::read_dir(temp)?.flatten().collect();
    noted.retain(|setup| {
        let (start, file) = (
            format!("{name}-{}-updater-", setup.version),
            format!("{name}-{}-installer.exe", setup.version),
        );
        let mut mine = (folders.iter())
            .filter(|f| f.file_name().to_string_lossy().starts_with(&start))
            .map(|f| f.path());
        // One that is still running can't be removed yet, so its note stays.
        is_version(&setup.version) && mine.any(|f| remove(&f, &file, setup).is_err())
    });
    match noted.is_empty() {
        true => fs::remove_file(list(data)),
        false => write(data, &noted),
    }
}

/// Such as 1.20.3, as all releases are called.
fn is_version(text: &str) -> bool {
    let parts: Vec<_> = text.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok())
}

/// Removes a folder if it holds the noted installer and nothing else, or nothing at all.
/// Any other folder stays, and that is no error.
fn remove(folder: &Path, file: &str, setup: &Setup) -> io::Result<()> {
    // While it's open, nobody can put another folder or a link in its place.
    let held = open(folder, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
    let about = held.metadata()?;
    let made = (about.creation_time() / 10_000_000) as i64 - 11_644_473_600;
    let in_time = (-1..SOON).contains(&(made - setup.at));
    if !about.is_dir() || is_link(&about) || !in_time {
        return Ok(());
    }
    let inside = fs::read_dir(folder)?.collect::<io::Result<Vec<_>>>()?;
    match &inside[..] {
        [] => {}
        [one] if one.file_name() == file => {
            // Nobody can write to it until it's gone.
            let mut open = open(&one.path(), FILE_SHARE_READ | FILE_SHARE_DELETE)?;
            let about = open.metadata()?;
            if !about.is_file() || is_link(&about) || about.len() != setup.size {
                return Ok(());
            }
            let mut bytes = Vec::with_capacity(setup.size as usize);
            io::Read::read_to_end(&mut open, &mut bytes)?;
            if hash(&bytes) != setup.hash {
                return Ok(());
            }
            fs::remove_file(one.path())?;
        }
        _ => return Ok(()),
    }
    drop(held);
    // Fails if there is something in it again.
    fs::remove_dir(folder)
}

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const FILE_SHARE_DELETE: u32 = 4;

/// Opens a file or a folder itself, and not what a link there leads to.
fn open(path: &Path, share: u32) -> io::Result<File> {
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    (OpenOptions::new().read(true).share_mode(share))
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)
}

fn is_link(about: &fs::Metadata) -> bool {
    const REPARSE_POINT: u32 = 0x400;
    about.file_attributes() & REPARSE_POINT != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, env, process, process::Command};

    /// A made-up temporary folder, and one for DiskPier's own data.
    struct Lab(PathBuf);

    impl Lab {
        fn new(name: &str) -> Self {
            let top = env::temp_dir().join(format!("diskpier-left-{name}-{}", process::id()));
            let _ = fs::remove_dir_all(&top);
            for folder in ["temp", "data", "mine"] {
                fs::create_dir_all(top.join(folder)).unwrap();
            }
            Self(top)
        }
        fn put(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fn note(&self, version: &str, bytes: &str) {
            note(
                &self.0.join("data"),
                version,
                bytes.as_bytes(),
                crate::now(),
            )
            .unwrap();
        }
        fn tidy(&self) {
            tidy(&self.0.join("temp"), &self.0.join("data"), "DiskPier").unwrap();
        }
        /// Every file with its content, and every folder.
        fn all(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
            let (mut out, mut folders) = (BTreeMap::new(), vec![]);
            folders.extend([self.0.join("temp"), self.0.join("mine")]);
            while let Some(folder) = folders.pop() {
                for e in fs::read_dir(&folder).unwrap().flatten() {
                    let is_folder = e.file_type().unwrap().is_dir();
                    out.insert(e.path(), fs::read(e.path()).ok());
                    if is_folder {
                        folders.push(e.path());
                    }
                }
            }
            out
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const SETUP: &str = r"temp\DiskPier-0.2.0-updater-aB3xYz\DiskPier-0.2.0-installer.exe";

    #[test]
    fn a_real_leftover_goes_and_its_note_too() {
        let lab = Lab::new("real");
        lab.note("0.2.0", "the installer");
        lab.put(SETUP, "the installer");
        // It still runs.
        let running = open(&lab.0.join(SETUP), FILE_SHARE_READ).unwrap();
        lab.tidy();
        assert!(lab.0.join(SETUP).exists() && !read(&lab.0.join("data")).is_empty());
        drop(running);
        lab.tidy();
        assert!(lab.all().is_empty());
        assert_eq!(fs::read_dir(lab.0.join("data")).unwrap().count(), 0);
        // From now on, the same names are somebody else's.
        lab.put(SETUP, "the installer");
        lab.tidy();
        assert!(lab.0.join(SETUP).exists());
    }

    #[test]
    fn nothing_goes_without_a_note_that_fits() {
        let lab = Lab::new("other");
        // What was reported.
        lab.put(
            r"temp\DiskPier-notes-updater-backup\DiskPier-notes-installer.exe",
            "mine",
        );
        lab.put(r"temp\DiskPier-notes-updater-backup\notes.txt", "my notes");
        for version in ["notes", "..", "1.2", "0.2.0.1", "0.2.0-x", "", "1.2.+"] {
            lab.put(
                &format!(r"temp\DiskPier-{version}-updater-a\DiskPier-{version}-installer.exe"),
                "mine",
            );
        }
        lab.put(SETUP, "mine");
        lab.put(
            r"temp\DiskPier-0.3.0-updater-a\DiskPier-0.3.0-installer.exe",
            "mine",
        );
        let before = lab.all();
        lab.tidy();
        assert_eq!(lab.all(), before, "without any note");
        // The same version with other bytes, of the same length and not.
        lab.note("0.2.0", "MINE");
        lab.note("0.2.0", "the installer");
        // A damaged or changed note.
        for version in ["notes", "..", "1.2", "0.2.0.1", "0.2.0-x", "", "1.2.+"] {
            lab.note(version, "mine");
        }
        // Made long before the update, or long after it.
        let data = lab.0.join("data");
        note(&data, "0.3.0", b"mine", crate::now() + 3600).unwrap();
        note(&data, "0.3.0", b"mine", crate::now() - 3600).unwrap();
        lab.tidy();
        assert_eq!(lab.all(), before);
        assert!(read(&data).is_empty(), "notes about nothing pile up");
        fs::write(list(&data), "{broken").unwrap();
        lab.tidy();
        assert_eq!(lab.all(), before);
    }

    #[test]
    fn a_folder_with_anything_else_in_it_stays_whole() {
        let lab = Lab::new("more");
        lab.note("0.2.0", "the installer");
        lab.put(SETUP, "the installer");
        lab.put(r"temp\DiskPier-0.2.0-updater-aB3xYz\notes.txt", "my notes");
        lab.put(r"temp\DiskPier-0.2.0-updater-b\other.exe", "the installer");
        lab.put(
            r"temp\DiskPier-0.2.0-updater-c\DiskPier-0.2.0-installer.exe\a.txt",
            "mine",
        );
        lab.put(r"temp\DiskPier-0.2.0-updater-file", "the installer");
        let before = lab.all();
        lab.tidy();
        assert_eq!(lab.all(), before);
    }

    #[test]
    fn links_are_never_followed() {
        let lab = Lab::new("links");
        lab.note("0.2.0", "the installer");
        lab.put(r"mine\DiskPier-0.2.0-installer.exe", "the installer");
        // The folder is a link to somebody's folder that looks just right.
        let link = lab.0.join(r"temp\DiskPier-0.2.0-updater-link");
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &lab.0.join("mine")])
            .output();
        assert!(made.unwrap().status.success());
        // So is the installer in a real folder. That one leads to a folder, because links to
        // files take more rights.
        let inner = lab.0.join(SETUP);
        fs::create_dir(inner.parent().unwrap()).unwrap();
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&inner, &lab.0.join("mine")])
            .output();
        assert!(made.unwrap().status.success());
        let before = lab.all();
        lab.tidy();
        assert_eq!(lab.all(), before);
        assert!(link.exists() && inner.exists());
        fs::remove_dir(link).unwrap();
        fs::remove_dir(inner).unwrap();
    }
}

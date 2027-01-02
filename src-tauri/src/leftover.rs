//! The installer of an update still runs when DiskPier ends, so it stays in the temporary
//! folder. DiskPier notes what it is about to put there, and later removes only that. The
//! name of a folder proves nothing, because anybody can make one with that name.

use std::{
    fs::{self, File, OpenOptions},
    hash::{DefaultHasher, Hasher},
    io::{self, ErrorKind, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use diskpier_clean::{delete, identity_of};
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
    /// Not known before the updater has put it there. Nothing is ever removed without it.
    #[serde(default)]
    place: Option<Place>,
}

/// Where it is, and which folder and file that is. A copy has other numbers.
#[derive(Serialize, Deserialize, PartialEq)]
struct Place {
    name: String,
    folder: String,
    file: String,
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

/// Right before an installer is put into the temporary folder and started. If this fails,
/// [`locate`] must not follow, because it would find an older note.
pub fn note(data: &Path, version: &str, bytes: &[u8], at: i64) -> io::Result<()> {
    let mut all = read(data);
    // Nobody will ever know where these went.
    all.retain(|s| s.place.is_some());
    all.push(Setup {
        version: version.to_owned(),
        size: bytes.len() as u64,
        hash: hash(bytes),
        at,
        place: None,
    });
    write(data, &all)
}

/// The installer didn't start, so its note is of no use.
pub fn forget(data: &Path) -> io::Result<()> {
    let mut all = read(data);
    all.retain(|s| s.place.is_some());
    keep(data, &all)
}

/// Right after the updater has put it there, and before it starts. From then on, only that
/// very file counts.
pub fn locate(temp: &Path, data: &Path, name: &str) -> io::Result<()> {
    let mut noted = read(data);
    let Some(mut setup) = noted.pop_if(|s| s.place.is_none()) else {
        return Ok(());
    };
    let mut fits = Vec::new();
    for folder in candidates(temp, name, &setup)? {
        let is_known = |s: &Setup| s.place.as_ref().is_some_and(|p| p.name == folder);
        if !noted.iter().any(is_known)
            && let Some(found) = find(temp, name, &setup, &folder, false)?
        {
            fits.push(found.place);
        }
    }
    // If there is a copy of it already, nobody can tell them apart, so both stay.
    if fits.len() == 1 {
        setup.place = fits.pop();
        noted.push(setup);
    }
    write(data, &noted)
}

/// Removes the installers of earlier updates, and only those that [`locate`] has seen.
/// Without a note, `temp` isn't even looked at.
pub fn tidy(temp: &Path, data: &Path, name: &str) -> io::Result<()> {
    let mut noted = read(data);
    if noted.is_empty() {
        return Ok(());
    }
    // One that is still running can't be removed yet, so its note stays.
    noted.retain(|setup| is_version(&setup.version) && remove(temp, name, setup).is_err());
    keep(data, &noted)
}

fn keep(data: &Path, all: &[Setup]) -> io::Result<()> {
    match all.is_empty() {
        true => fs::remove_file(list(data)),
        false => write(data, all),
    }
}

/// Such as 1.20.3, as all releases are called.
fn is_version(text: &str) -> bool {
    let parts: Vec<_> = text.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok())
}

/// Names of folders that the updater could have made for it.
fn candidates(temp: &Path, name: &str, setup: &Setup) -> io::Result<Vec<String>> {
    let start = format!("{name}-{}-updater-", setup.version);
    let all = fs::read_dir(temp)?.flatten();
    let names = all.filter_map(|f| f.file_name().into_string().ok());
    Ok(names.filter(|n| n.starts_with(&start)).collect())
}

/// Removes the installer and its folder. Anything that isn't surely it stays, and that is no
/// error.
fn remove(temp: &Path, name: &str, setup: &Setup) -> io::Result<()> {
    // What only looks like it could be somebody's copy, even if there is just one.
    let Some(place) = &setup.place else {
        return Ok(());
    };
    if !candidates(temp, name, setup)?.contains(&place.name) {
        return Ok(());
    }
    let Some(found) = find(temp, name, setup, &place.name, true)? else {
        return remove_empty(&temp.join(&place.name), place);
    };
    if found.place != *place {
        return Ok(());
    }
    delete(&found.file)?;
    drop(found.file);
    // Fails if there is something in it again.
    delete(&found.folder)
}

/// The installer can be gone already, while something still had its folder open.
fn remove_empty(path: &Path, place: &Place) -> io::Result<()> {
    let folder = open_to(DELETE, path, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
    let is_it = identity_of(&folder)?.text() == place.folder;
    match is_it && fs::read_dir(path)?.next().is_none() {
        true => delete(&folder),
        false => Ok(()),
    }
}

/// A folder with the noted installer and nothing else. While it's open, nobody can change
/// either of them.
struct Found {
    place: Place,
    folder: File,
    file: File,
}

fn find(
    temp: &Path,
    name: &str,
    setup: &Setup,
    folder: &str,
    to_delete: bool,
) -> io::Result<Option<Found>> {
    let (path, access) = (temp.join(folder), if to_delete { DELETE } else { 0 });
    let held = match open_to(access, &path, FILE_SHARE_READ | FILE_SHARE_WRITE) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        held => held?,
    };
    let about = held.metadata()?;
    let made = (about.creation_time() / 10_000_000) as i64 - 11_644_473_600;
    let in_time = (-1..SOON).contains(&made.saturating_sub(setup.at));
    if !about.is_dir() || is_link(&about) || !in_time {
        return Ok(None);
    }
    let inside = fs::read_dir(&path)?.collect::<io::Result<Vec<_>>>()?;
    let wanted = format!("{name}-{}-installer.exe", setup.version);
    let [one] = &inside[..] else {
        return Ok(None);
    };
    if one.file_name() != *wanted {
        return Ok(None);
    }
    let mut file = open_to(access, &one.path(), FILE_SHARE_READ)?;
    let about = file.metadata()?;
    if !about.is_file() || is_link(&about) || about.len() != setup.size {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(setup.size as usize);
    file.read_to_end(&mut bytes)?;
    if hash(&bytes) != setup.hash {
        return Ok(None);
    }
    let place = Place {
        name: folder.to_owned(),
        folder: identity_of(&held)?.text(),
        file: identity_of(&file)?.text(),
    };
    Ok(Some(Found {
        place,
        folder: held,
        file,
    }))
}

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;

const DELETE: u32 = 0x0001_0000;

/// Opens a file or a folder itself for reading, and not what a link there leads to. `more` is
/// what else it's for.
fn open_to(more: u32, path: &Path, share: u32) -> io::Result<File> {
    const GENERIC_READ: u32 = 0x8000_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .access_mode(GENERIC_READ | more)
        .share_mode(share)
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

    fn open(path: &Path, share: u32) -> io::Result<File> {
        open_to(0, path, share)
    }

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
        lab.locate();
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

    const COPY: &str = r"temp\DiskPier-0.2.0-updater-backup\DiskPier-0.2.0-installer.exe";
    const EMPTY: &str = r"temp\DiskPier-0.2.0-updater-empty";

    impl Lab {
        fn locate(&self) {
            locate(&self.0.join("temp"), &self.0.join("data"), "DiskPier").unwrap();
        }
        /// As it is when the installer starts.
        fn update(&self, version: &str, folder: &str) -> PathBuf {
            self.note(version, "the installer");
            let file = format!(r"temp\{folder}\DiskPier-{version}-installer.exe");
            self.put(&file, "the installer");
            self.locate();
            self.0.join(file)
        }
        fn notes(&self) -> usize {
            read(&self.0.join("data")).len()
        }
    }

    #[test]
    fn one_note_removes_only_the_installer_it_is_about() {
        // Somebody copied it after the update, or before DiskPier looked.
        for (copied_early, located) in [(false, true), (true, true), (true, false)] {
            let lab = Lab::new(&format!("copy-{copied_early}-{located}"));
            lab.note("0.2.0", "the installer");
            lab.put(SETUP, "the installer");
            if copied_early {
                lab.put(COPY, "the installer");
            }
            if located {
                lab.locate();
            }
            lab.put(COPY, "the installer");
            fs::create_dir(lab.0.join(EMPTY)).unwrap();
            lab.tidy();
            assert!(lab.0.join(COPY).exists() && lab.0.join(EMPTY).exists());
            // With two that fit, nobody knows which one is DiskPier's.
            assert_eq!(lab.0.join(SETUP).exists(), copied_early);
            assert_eq!(lab.notes(), 0);
            lab.tidy();
            assert!(lab.0.join(COPY).exists() && lab.0.join(EMPTY).exists());
        }
    }

    #[test]
    fn a_copy_never_takes_the_place_of_the_installer() {
        let lab = Lab::new("gone");
        let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
        lab.put(COPY, "the installer");
        fs::remove_dir_all(real.parent().unwrap()).unwrap();
        lab.tidy();
        assert!(lab.0.join(COPY).exists());

        // The same place and bytes, but another file or folder.
        for folder_too in [false, true] {
            let lab = Lab::new("same-place");
            let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
            let aside = lab.0.join(r"mine\old");
            match folder_too {
                true => fs::rename(real.parent().unwrap(), aside).unwrap(),
                false => fs::rename(&real, aside).unwrap(),
            }
            lab.put(SETUP, "the installer");
            let before = lab.all();
            lab.tidy();
            assert_eq!(lab.all(), before);
            assert_eq!(lab.notes(), 0);
        }
    }

    #[test]
    fn an_empty_folder_goes_only_if_it_was_the_installers() {
        let lab = Lab::new("empty");
        let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
        fs::create_dir(lab.0.join(EMPTY)).unwrap();
        fs::remove_file(&real).unwrap();
        lab.tidy();
        assert!(!real.parent().unwrap().exists() && lab.0.join(EMPTY).exists());

        // Nothing says that this one was DiskPier's.
        let lab = Lab::new("only-empty");
        lab.note("0.2.0", "the installer");
        fs::create_dir(lab.0.join(EMPTY)).unwrap();
        lab.tidy();
        assert!(lab.0.join(EMPTY).exists());
    }

    #[test]
    fn a_locked_installer_goes_later_and_alone() {
        let lab = Lab::new("locked");
        let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
        lab.put(COPY, "the installer");
        let running = open(&real, FILE_SHARE_READ).unwrap();
        lab.tidy();
        assert!(real.exists() && lab.notes() == 1);
        drop(running);
        lab.tidy();
        assert!(!real.exists() && lab.0.join(COPY).exists() && lab.notes() == 0);

        // Without its place, one that can't be read could be either of them.
        let lab = Lab::new("locked-two");
        lab.note("0.2.0", "the installer");
        lab.put(SETUP, "the installer");
        lab.put(COPY, "the installer");
        let running = open(&lab.0.join(SETUP), 0).unwrap();
        lab.tidy();
        assert!(lab.0.join(SETUP).exists() && lab.0.join(COPY).exists());
        drop(running);
    }

    /// What can be in the temporary folder while DiskPier's own note says too little.
    #[test]
    fn a_note_without_a_place_removes_nothing() {
        let fits = [SETUP, COPY, EMPTY];
        // Nothing, one that fits, several of them, and folders that are empty.
        for there in 0..1 << fits.len() {
            let lab = Lab::new(&format!("no-place-{there}"));
            lab.note("0.2.0", "the installer");
            for (_, path) in (fits.iter().enumerate()).filter(|(n, _)| there & (1 << n) != 0) {
                match *path == EMPTY {
                    true => fs::create_dir(lab.0.join(path)).unwrap(),
                    false => lab.put(path, "the installer"),
                }
            }
            let before = lab.all();
            lab.tidy();
            assert_eq!(lab.all(), before, "{there}");
            assert_eq!(lab.notes(), 0, "{there}");
        }

        // As earlier versions wrote it, which didn't know about places.
        let lab = Lab::new("legacy");
        lab.put(SETUP, "the installer");
        let (at, hash) = (crate::now(), hash(b"the installer"));
        let text = format!(r#"[{{"version":"0.2.0","size":13,"hash":{hash},"at":{at}}}]"#);
        fs::write(list(&lab.0.join("data")), text).unwrap();
        assert_eq!(lab.notes(), 1, "it can be read");
        lab.tidy();
        assert!(lab.0.join(SETUP).exists() && lab.notes() == 0);
    }

    /// DiskPier or the PC stopped between two steps, and a later update goes well.
    #[test]
    fn an_older_unfinished_note_never_gets_a_place() {
        // It had put its installer there, or it hadn't.
        for written in [false, true] {
            let lab = Lab::new(&format!("older-{written}"));
            lab.note("0.1.9", "the installer");
            let old = lab.0.join(r"temp\DiskPier-0.1.9-updater-old");
            if written {
                let file = r"temp\DiskPier-0.1.9-updater-old\DiskPier-0.1.9-installer.exe";
                lab.put(file, "the installer");
            }
            lab.note("0.2.0", "the installer");
            assert_eq!(lab.notes(), 1, "only the new one");
            lab.put(SETUP, "the installer");
            lab.locate();
            // Asking once more changes nothing.
            lab.put(COPY, "the installer");
            lab.locate();
            lab.tidy();
            assert!(!lab.0.join(SETUP).exists() && lab.0.join(COPY).exists());
            assert_eq!(old.exists(), written);
        }

        // Several of them, as a file from an earlier version can have, and one is confirmed.
        let lab = Lab::new("pending");
        let confirmed = lab.update("0.1.9", "DiskPier-0.1.9-updater-old");
        let file = list(&lab.0.join("data"));
        let text = fs::read(&file).unwrap();
        let mut all: Vec<serde_json::Value> = serde_json::from_slice(&text).unwrap();
        for version in ["0.2.0", "0.1.9", "0.2.0"] {
            let mut one = all[0].clone();
            one["version"] = version.into();
            one["place"] = serde_json::Value::Null;
            all.push(one);
        }
        fs::write(&file, serde_json::to_vec(&all).unwrap()).unwrap();
        lab.put(SETUP, "the installer");
        lab.put(COPY, "the installer");
        assert_eq!(lab.notes(), 4);
        lab.tidy();
        assert!(!confirmed.parent().unwrap().exists());
        assert!(lab.0.join(SETUP).exists() && lab.0.join(COPY).exists());
        assert_eq!(lab.notes(), 0);
    }

    #[test]
    fn a_place_that_could_not_be_saved_counts_as_unknown() {
        let lab = Lab::new("unsaved");
        let data = lab.0.join("data");
        let earlier = lab.update("0.1.9", "DiskPier-0.1.9-updater-old");
        lab.note("0.2.0", "the installer");
        lab.put(SETUP, "the installer");
        // Nothing can be written there.
        let blocked = list(&data).with_extension("tmp");
        fs::create_dir(&blocked).unwrap();
        assert!(locate(&lab.0.join("temp"), &data, "DiskPier").is_err());
        assert!(note(&data, "0.3.0", b"x", crate::now()).is_err());
        assert!(forget(&data).is_err());
        assert_eq!(lab.notes(), 2);
        fs::remove_dir(blocked).unwrap();
        lab.tidy();
        // The one before it is still known.
        assert!(lab.0.join(SETUP).exists() && !earlier.exists());
        assert_eq!(lab.notes(), 0);
    }

    #[test]
    fn damaged_or_missing_notes_remove_nothing() {
        let lab = Lab::new("broken");
        let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
        let file = list(&lab.0.join("data"));
        let whole = fs::read(&file).unwrap();
        let before = lab.all();
        for end in 0..whole.len() {
            fs::write(&file, &whole[..end]).unwrap();
            lab.tidy();
            assert_eq!(lab.all(), before, "{end}");
        }
        fs::remove_file(&file).unwrap();
        lab.tidy();
        assert_eq!(lab.all(), before);
        // Whole again, it still works.
        fs::write(&file, &whole).unwrap();
        lab.tidy();
        assert!(!real.exists() && !file.exists());
    }

    #[test]
    fn each_of_several_notes_removes_its_own() {
        let lab = Lab::new("several");
        // The first try of the same version didn't start.
        let all = [
            lab.update("0.2.0", "DiskPier-0.2.0-updater-first"),
            lab.update("0.2.0", "DiskPier-0.2.0-updater-second"),
            lab.update("0.3.0", "DiskPier-0.3.0-updater-third"),
        ];
        assert_eq!(lab.notes(), 3);
        lab.put(COPY, "the installer");
        lab.tidy();
        assert!(all.iter().all(|f| !f.parent().unwrap().exists()));
        assert!(lab.0.join(COPY).exists() && lab.notes() == 0);
    }

    #[test]
    fn a_located_installer_with_company_or_changes_stays() {
        type Change = fn(&Path);
        let changes: [Change; 3] = [
            |real| fs::write(real.with_file_name("notes.txt"), "my notes").unwrap(),
            |real| fs::write(real, "THE INSTALLER").unwrap(),
            |real| {
                // A link where the folder was leads to somebody's folder that looks the same.
                let (folder, mine) = (real.parent().unwrap(), r"..\..\mine\moved");
                let mine = folder.join(mine);
                fs::rename(folder, folder.join(r"..\..\mine\moved")).unwrap();
                let made = Command::new("cmd")
                    .args(["/c", "mklink", "/J"])
                    .args([folder, &mine])
                    .output();
                assert!(made.unwrap().status.success());
            },
        ];
        for (n, change) in changes.iter().enumerate() {
            let lab = Lab::new(&format!("changed-{n}"));
            let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
            change(&real);
            let before = lab.all();
            lab.tidy();
            assert_eq!(lab.all(), before, "{n}");
            let _ = fs::remove_dir(real.parent().unwrap());
        }
    }

    #[test]
    fn a_damaged_place_removes_nothing() {
        let lab = Lab::new("damaged");
        for damage in ["\"folder\":\"", "\"file\":\"", "\"name\":\""] {
            let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
            let file = list(&lab.0.join("data"));
            let text = fs::read_to_string(&file).unwrap();
            fs::write(&file, text.replace(damage, &format!("{damage}0"))).unwrap();
            lab.tidy();
            assert!(real.exists() && lab.notes() == 0, "{damage}");
            fs::remove_dir_all(real.parent().unwrap()).unwrap();
        }
        // No installer is this old or this big.
        for (key, value) in [("at", i64::MIN), ("at", i64::MAX), ("size", i64::MAX)] {
            let real = lab.update("0.2.0", "DiskPier-0.2.0-updater-aB3xYz");
            let file = list(&lab.0.join("data"));
            let mut all: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            all[0][key] = value.into();
            fs::write(&file, all.to_string()).unwrap();
            lab.tidy();
            assert!(real.exists() && lab.notes() == 0, "{key}");
            fs::remove_dir_all(real.parent().unwrap()).unwrap();
        }
    }
}

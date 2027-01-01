//! Saves DiskPier's own files, so that a full drive, a crash or a power cut leaves
//! either the old file or the new one, and never half of one.

use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    thread,
    time::Duration,
};

/// Where a file is written before it gets its real name. Tests put a drive here that
/// fails.
trait Draft: Write {
    /// Returns once everything is really on the drive.
    fn sync(&mut self) -> io::Result<()>;
}

impl Draft for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_all()
    }
}

/// Writes `draft` in the same folder, and gives it the name `file` only once all of it is
/// on the drive. Until then, the old file stays as it is.
pub fn save(
    file: &Path,
    draft: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    save_to(file, draft, create, write)
}

/// Nobody else can open it meanwhile, so two saves at once can't write into each other.
fn create(draft: &Path) -> io::Result<File> {
    let mut options = File::options();
    let options = options
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0);
    patient(|| options.open(draft))
}

fn save_to<D: Draft>(
    file: &Path,
    draft: &Path,
    create: impl FnOnce(&Path) -> io::Result<D>,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let done = create(draft).and_then(|out| {
        let mut out = BufWriter::with_capacity(64 * 1024, out);
        write(&mut out)?;
        // Dropping the buffer would hide an error in its last part.
        let mut out = out.into_inner().map_err(io::IntoInnerError::into_error)?;
        out.sync()?;
        drop(out);
        patient(|| fs::rename(draft, file))
    });
    if done.is_err() {
        // It may not be there, and what went wrong first is what matters.
        let _ = fs::remove_file(draft);
    }
    done
}

/// Access denied, sharing, locked, or a folder that isn't empty yet. Virus scanners
/// and search cause these for a moment. So does an open file, for longer.
pub fn is_brief(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32 | 33 | 145))
}

/// Tries again for a second and a half if the reason may be gone by then.
pub fn patient<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for wait in [50, 150, 400, 800] {
        match f() {
            Err(e) if is_brief(&e) => thread::sleep(Duration::from_millis(wait)),
            done => return done,
        }
    }
    f()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, path::PathBuf, process};

    /// A drive with room for only so many bytes, or that fails at the very end.
    struct Full {
        file: File,
        room: usize,
        syncs: bool,
    }

    impl Write for Full {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if self.room == 0 {
                return Err(io::ErrorKind::StorageFull.into());
            }
            let n = self.file.write(&data[..data.len().min(self.room)])?;
            self.room -= n;
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }

    impl Draft for Full {
        fn sync(&mut self) -> io::Result<()> {
            match self.syncs {
                true => self.file.sync_all(),
                false => Err(io::Error::other("the cable came loose")),
            }
        }
    }

    fn place(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let top = env::temp_dir().join(format!("diskpier-save-{}-{name}", process::id()));
        let _ = fs::remove_dir_all(&top);
        fs::create_dir(&top).unwrap();
        let (file, draft) = (top.join("a.json"), top.join("a.tmp"));
        fs::write(&file, "old").unwrap();
        (top, file, draft)
    }

    #[test]
    fn a_failure_at_any_moment_leaves_the_old_file() {
        let (top, file, draft) = place("full");
        let text = vec![b'x'; 200_000];
        // Nothing fits, it ends midway, or only the last byte is missing. That last part
        // is still in the buffer when everything seems to be written.
        for (room, syncs) in [
            (0, true),
            (70_000, true),
            (199_999, true),
            (usize::MAX, false),
        ] {
            let create = |p: &Path| {
                let file = File::create(p)?;
                Ok(Full { file, room, syncs })
            };
            let done = save_to(&file, &draft, create, |out| out.write_all(&text));
            assert!(done.is_err(), "{room} {syncs}");
            assert_eq!(fs::read(&file).unwrap(), b"old");
            assert!(!draft.exists());
        }
        // One small enough to fit in the buffer fails only when that is emptied.
        let create = |p: &Path| {
            let file = File::create(p)?;
            Ok(Full {
                file,
                room: 0,
                syncs: true,
            })
        };
        let e = save_to(&file, &draft, create, |out| out.write_all(b"new")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::StorageFull);
        assert_eq!(fs::read(&file).unwrap(), b"old");

        // What makes the text can fail too.
        let done = save(&file, &draft, |out| {
            out.write_all(b"half of ")?;
            Err(io::Error::other("no more"))
        });
        assert!(done.is_err() && !draft.exists());
        assert_eq!(fs::read(&file).unwrap(), b"old");
        save(&file, &draft, |out| out.write_all(&text)).unwrap();
        assert_eq!(fs::read(&file).unwrap(), text);
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_replaced_stays() {
        let (top, file, draft) = place("locked");
        // Open in a way that nobody else may replace it.
        let open = File::options().read(true).share_mode(1).open(&file);
        let open = open.unwrap();
        let new = |out: &mut dyn Write| out.write_all(b"new");
        assert!(save(&file, &draft, new).is_err());
        assert!(!draft.exists());
        drop(open);
        assert_eq!(fs::read(&file).unwrap(), b"old");
        // Only for a moment, as a virus scanner would.
        let open = File::options().read(true).share_mode(1).open(&file);
        let open = open.unwrap();
        thread::scope(|s| {
            s.spawn(move || {
                thread::sleep(Duration::from_millis(100));
                drop(open);
            });
            save(&file, &draft, new).unwrap();
        });
        assert_eq!(fs::read(&file).unwrap(), b"new");

        // No permission to make a file there.
        fs::create_dir(&draft).unwrap();
        assert!(save(&file, &draft, new).is_err());
        assert!(save(&top.join(r"none\a"), &top.join(r"none\b"), new).is_err());
        fs::remove_dir_all(top).unwrap();
    }

    /// The process ended while it was still writing.
    #[test]
    fn a_draft_that_was_left_behind_is_in_nobodys_way() {
        let (top, file, draft) = place("left");
        fs::write(&draft, "half of someth").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"old");
        save(&file, &draft, |out| out.write_all(b"new")).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert!(!draft.exists());
        fs::remove_dir_all(top).unwrap();
    }
}

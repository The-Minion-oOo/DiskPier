//! Files that somebody replaces or edits while a clearing is under way, with the same name,
//! size and dates as before.

use super::{safety::age, *};
use std::{
    ffi::OsString,
    fs::{File, FileTimes},
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    os::windows::{ffi::OsStringExt, fs::FileTimesExt, io::AsRawHandle},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FileBasicInfo,
        SetFileInformationByHandle,
    },
    System::Memory::{
        CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
    },
};

const INDEX: &str = r"left\index.js";
const OTHER_TAG: &[u8] = b"unapproved addition after interruption";

/// What somebody does to a file. All of them leave as many bytes of 8 as there were of 7.
type Change = fn(&Path);

fn dates(file: &Path) -> FileTimes {
    let old = fs::metadata(file).unwrap();
    FileTimes::new()
        .set_created(old.created().unwrap())
        .set_modified(old.modified().unwrap())
}

fn open(file: &Path) -> File {
    (OpenOptions::new().read(true).write(true).open(file)).unwrap()
}

fn eights(file: &Path) -> Vec<u8> {
    vec![8u8; fs::metadata(file).unwrap().len() as usize]
}

fn save(file: &Path) {
    fs::write(file, eights(file)).unwrap();
}

fn edit(file: &Path) {
    let (dates, new) = (dates(file), eights(file));
    let mut file = open(file);
    file.write_all(&new).unwrap();
    file.set_times(dates).unwrap();
}

fn replace(file: &Path) {
    let (dates, new, aside) = (dates(file), eights(file), file.with_extension("aside"));
    fs::rename(file, &aside).unwrap();
    fs::write(file, new).unwrap();
    open(file).set_times(dates).unwrap();
    // As an editor does it. Otherwise the old file would be one more that stays.
    fs::remove_file(aside).unwrap();
}

/// Also keeps Windows from noting the time of the change, as some backup programs do.
fn edit_unseen(file: &Path) {
    let (new, mut file) = (eights(file), open(file));
    let keep = FILE_BASIC_INFO {
        CreationTime: -1,
        LastAccessTime: -1,
        LastWriteTime: -1,
        ChangeTime: -1,
        FileAttributes: 0,
    };
    // SAFETY: the handle is open, and the size is that of the struct.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw const keep).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    assert_ne!(ok, 0);
    file.write_all(&new).unwrap();
}

/// Windows writes that out later, and only then the file counts as changed.
fn edit_through_memory(file: &Path) {
    let (new, file) = (eights(file), open(file));
    // SAFETY: the file is open and exactly as long as `new`, and so is the view of it. Both
    // handles are closed once.
    unsafe {
        let file = file.as_raw_handle();
        let map = CreateFileMappingW(
            file,
            std::ptr::null(),
            PAGE_READWRITE,
            0,
            0,
            std::ptr::null(),
        );
        let view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, 0);
        assert!(!view.Value.is_null());
        std::ptr::copy_nonoverlapping(new.as_ptr(), view.Value.cast(), new.len());
        assert_ne!(UnmapViewOfFile(view), 0);
        assert_ne!(CloseHandle(map), 0);
    }
}

const CHANGES: [(&str, Change); 5] = [
    ("saved as usual", save),
    ("edited, with its dates restored", edit),
    ("replaced, with its dates restored", replace),
    ("edited without any time", edit_unseen),
    ("edited through memory", edit_through_memory),
];

/// A website whose package has two files, and where they are until it's moved.
fn site() -> (Home, PathBuf) {
    let (h, modules) = Home::site();
    h.put(r"me\Codex\a\node_modules\left\other.js", vec![7u8; 4096]);
    age(&modules);
    (h, modules)
}

fn is_changed(file: &Path) -> bool {
    let data = fs::read(file).unwrap_or_default();
    !data.is_empty() && data.iter().all(|b| *b == 8)
}

impl Home {
    /// Where the folder is now.
    fn now(&self, modules: &Path) -> PathBuf {
        match modules.exists() {
            true => modules.to_owned(),
            false => self.held(),
        }
    }
}

#[test]
fn what_changes_after_the_preview_survives() {
    at_once(&CHANGES, |(how, change)| {
        // Before the last check.
        let (h, modules) = site();
        let seen = h.look(&modules).unwrap();
        change(&modules.join(INDEX));
        let done = h.clear_seen(&seen).map(|done| done.kept);
        assert!(is_changed(&modules.join(INDEX)), "{how}: {done:?}");

        // After it, up to the first file that goes.
        for step in [
            Step::Checked,
            Step::Noted,
            Step::Moved,
            Step::Returned,
            Step::Listing,
            Step::Deleting,
        ] {
            let about = format!("{how}, {step:?}");
            let (h, modules) = site();
            let done = h.meddle(&modules, step, || {
                change(&h.now(&modules).join(INDEX));
                Ok(())
            });
            let done = done.unwrap();
            assert!(is_changed(&modules.join(INDEX)), "{about}: {done:?}");
            assert!(done.kept.contains(&modules.join(INDEX)), "{about}");
            assert!(!modules.join(r"left\other.js").exists(), "{about}");
            assert!(done.bytes < BIG as u64, "{about}: {done:?}");
            assert_eq!(h.history()[0].bytes, done.bytes, "{about}");
            h.store_is_empty();
        }
    });
}

#[test]
fn what_changes_after_an_interruption_survives() {
    at_once(&CHANGES, |(how, change)| {
        // Nothing is deleted yet, so it's all put back.
        for step in [Step::Moved, Step::Listing] {
            let (h, modules) = site();
            h.crash(&modules, step, 1);
            change(&h.held().join(INDEX));
            let done = h.settle(|s, job| s.finish(job));
            // Only right before deleting does DiskPier make Windows write out what waits.
            if *how == "edited through memory" {
                assert_eq!(done.unwrap(), [modules.join(INDEX)]);
            } else {
                assert!(done.is_err(), "{how}, {step:?}");
                h.settle(|s, job| s.put_back(&job)).unwrap();
            }
            assert!(is_changed(&modules.join(INDEX)), "{how}, {step:?}");
            h.store_is_empty();
        }

        // Once it has begun, only the changed file is left, however often it's interrupted.
        let (h, modules) = site();
        h.crash(&modules, Step::Deleting, 1);
        for _ in 0..3 {
            change(&h.held().join(INDEX));
            let mut job = h.job();
            let die = panic::AssertUnwindSafe(|| {
                let mut hook = |_| panic::resume_unwind(Box::new("power cut"));
                h.store().complete(&mut job, None, &mut hook)
            });
            assert!(panic::catch_unwind(die).is_err());
        }
        let kept = h.settle(|s, job| s.finish(job)).unwrap();
        assert_eq!(kept, [modules.join(INDEX)], "{how}");
        assert!(is_changed(&modules.join(INDEX)), "{how}");
        assert!(!modules.join(r"left\other.js").exists(), "{how}");
        h.store_is_empty();
    });
}

#[test]
fn what_did_not_change_goes_after_an_interruption() {
    for step in [Step::Moved, Step::Listing, Step::Deleting, Step::Removing] {
        let (h, modules) = site();
        h.crash(&modules, step, 1);
        // Reading it isn't a change.
        assert_eq!(fs::read(h.held().join(INDEX)).unwrap(), vec![7u8; BIG]);
        assert!(h.settle(|s, job| s.finish(job)).unwrap().is_empty());
        assert!(!modules.exists(), "{step:?}");
        h.store_is_empty();
    }
}

/// Every name of a file shows the same content, so the last one has to stay.
#[test]
fn a_changed_file_with_several_names_keeps_one() {
    at_once(&CHANGES[..2], |(how, change)| {
        for outside in [false, true] {
            for step in [Step::Checked, Step::Deleting] {
                let (h, modules) = site();
                let second = match outside {
                    true => h.0.join("elsewhere.js"),
                    false => modules.join(r"left\second.js"),
                };
                fs::hard_link(modules.join(INDEX), &second).unwrap();
                let done = h.meddle(&modules, step, || {
                    change(&h.now(&modules).join(INDEX));
                    Ok(())
                });
                let left = [modules.join(INDEX), second];
                let about = format!("{how}, {outside}, {step:?}: {done:?}");
                assert!(left.iter().any(|f| is_changed(f)), "{about}");
                h.store_is_empty();
            }
        }
    });
    // Nobody changed this one, so DiskPier's own deleting must not count as a change. The
    // other name can be in a section or folder that comes later.
    let (h, modules) = site();
    h.put(r"me\Codex\a\.next\cache\own.js", vec![7u8; BIG]);
    let next = h.at(".next");
    for name in [modules.join(r"left\a.js"), next.join(r"cache\b.js")] {
        fs::hard_link(modules.join(INDEX), name).unwrap();
    }
    let both = [h.see(&modules).unwrap(), h.see(&next).unwrap()];
    for seen in both {
        assert!(h.clear_seen(&seen).unwrap().kept.is_empty());
    }
    assert!(!modules.exists() && !next.exists());
}

/// Without knowing what a file is, nothing can be agreed to.
#[test]
fn what_windows_says_nothing_about_is_refused() {
    let device = File::open("NUL").unwrap();
    assert!(win::about(&device).is_err());
    let (h, modules) = site();
    let (_, found) = plan::while_reading(0, |asking| {
        asking.next_part(&modules);
        asking.about(INDEX.into());
        asking.about(r"left\gone.js".into());
    });
    assert!(found.is_err());
    assert!(h.clear(&modules).is_ok());
}

/// Version 0.1.0 wasn't out yet, but somebody may have built DiskPier. Its first lists and
/// digests knew nothing that tells a restored date.
#[test]
fn records_without_change_times_only_put_back() {
    for deleting in [false, true] {
        let (h, modules) = site();
        let step = if deleting {
            Step::Deleting
        } else {
            Step::Moved
        };
        h.crash(&modules, step, 1);
        let id = h.held().file_name().unwrap().to_owned();
        let note = h.0.join("store").join(id).with_extension("note");
        let text = fs::read_to_string(&note).unwrap();
        let mut lines: Vec<&str> = text.lines().collect();
        // `5-` and two numbers, where the first kind had one.
        lines[5] = lines[5].rsplit_once('-').unwrap().0;
        fs::write(&note, lines.join("\n") + "\n").unwrap();
        if deleting {
            let all = vec![[1u64, 2, 3]];
            let mut sum = DefaultHasher::new();
            all.hash(&mut sum);
            let mut raw = b"diskpier list 1\n".to_vec();
            for n in all.as_flattened().iter().chain([&sum.finish()]) {
                raw.extend(n.to_le_bytes());
            }
            fs::write(note.with_extension("list"), raw).unwrap();
        }
        edit(&h.held().join(INDEX));
        let job = h.job();
        assert!(job.deleting == deleting && !job.can_finish() && job.line.is_some());
        assert!(h.store().finish(job).is_err());
        h.settle(|s, job| match deleting {
            true => s.put_back_rest(&job),
            false => s.put_back(&job),
        })
        .unwrap();
        assert!(is_changed(&modules.join(INDEX)));
        assert!(modules.join(r"left\other.js").exists());
        h.store_is_empty();
    }
}

/// A build folder of each kind, and a file in it that goes.
fn kinds() -> [(Home, PathBuf); 2] {
    let next = Home::site().0;
    next.put(r"me\Codex\a\.next\cache\own.js", vec![7u8; BIG]);
    next.put(r"me\Codex\a\.next\BUILD_ID", "x");
    let folder = next.at(".next");
    [Home::site(), (next, folder)]
}

/// Only Cargo's own marker is known to DiskPier, and only in Cargo's folder.
#[test]
fn a_new_marker_is_like_any_new_file() {
    for step in [
        Step::Moved,
        Step::Returned,
        Step::Listing,
        Step::Deleting,
        Step::Removing,
    ] {
        for (h, top) in kinds() {
            let about = format!("{step:?}, {}", top.display());
            h.crash(&top, step, 1);
            fs::write(h.held().join(CARGO_TAG), OTHER_TAG).unwrap();
            let job = h.job();
            if job.deleting {
                h.store().finish(job).unwrap();
            } else {
                assert!(h.store().finish(job).is_err(), "{about}");
                assert_eq!(fs::read(h.held().join(CARGO_TAG)).unwrap(), OTHER_TAG);
                h.settle(|s, job| s.put_back(&job)).unwrap();
            }
            assert_eq!(fs::read(top.join(CARGO_TAG)).unwrap(), OTHER_TAG, "{about}");
            h.store_is_empty();
        }
        // The same without an interruption.
        for (h, top) in kinds() {
            let mut first = true;
            h.meddle(&top, step, || match std::mem::take(&mut first) {
                true => fs::write(h.held().join(CARGO_TAG), OTHER_TAG),
                false => Ok(()),
            })
            .unwrap();
            let left = fs::read(top.join(CARGO_TAG)).unwrap();
            assert_eq!(left, OTHER_TAG, "{step:?}, {}", top.display());
            h.store_is_empty();
        }
    }
}

#[test]
fn cargos_marker_counts_only_while_it_is_the_same() {
    // It's back already, or not yet.
    for step in [Step::Moved, Step::Returned, Step::Deleting] {
        let (h, target) = Home::project();
        h.crash(&target, step, 1);
        h.settle(|s, job| s.finish(job)).unwrap();
        assert_eq!(tree(&target), only_mine(), "{step:?}");
    }
    // Somebody writes something else into it, or puts another file there. Cargo takes it for
    // its own by the first line.
    let changes: [Change; 3] = [
        |tag| fs::write(tag, [TAG.as_bytes(), OTHER_TAG].concat()).unwrap(),
        |tag| {
            let dates = dates(tag);
            let text = TAG.replace("cargo", "CARGO");
            open(tag).write_all(text.as_bytes()).unwrap();
            open(tag).set_times(dates).unwrap();
        },
        |tag| {
            let dates = dates(tag);
            fs::rename(tag, tag.with_extension("old")).unwrap();
            fs::write(tag, TAG.replace("cargo", "CARGO")).unwrap();
            open(tag).set_times(dates).unwrap();
        },
    ];
    at_once(&changes, |change| {
        let (h, target) = Home::project();
        age(&target);
        let seen = h.look(&target).unwrap();
        change(&target.join(CARGO_TAG));
        let new = fs::read(target.join(CARGO_TAG)).unwrap();
        let _ = h.clear_seen(&seen);
        assert_eq!(fs::read(target.join(CARGO_TAG)).unwrap(), new);

        for step in [Step::Moved, Step::Deleting] {
            let (h, target) = Home::project();
            age(&target);
            h.crash(&target, step, 1);
            // With a file of the person in the folder, Cargo's marker is back with it.
            let here = match step {
                Step::Moved => h.held(),
                _ => target.clone(),
            };
            change(&here.join(CARGO_TAG));
            let job = h.job();
            if job.deleting {
                h.store().finish(job).unwrap();
            } else {
                assert!(h.store().finish(job).is_err());
                h.settle(|s, job| s.put_back(&job)).unwrap();
            }
            assert_eq!(fs::read(target.join(CARGO_TAG)).unwrap(), new, "{step:?}");
            h.store_is_empty();
        }
    });
}

/// A note that was changed says nothing about what a person agreed to.
#[test]
fn a_damaged_digest_deletes_nothing() {
    let damage: [fn(&str) -> String; 4] = [
        |digest| digest.replace('-', "+"),
        |digest| format!("{digest}-0000000000000000"),
        |digest| digest[..digest.len() - 1].to_owned(),
        |digest| {
            let (rest, _) = digest.rsplit_once('-').unwrap();
            format!("{rest}-0123456789abcdef")
        },
    ];
    for (n, damage) in damage.into_iter().enumerate() {
        let (h, target) = Home::project();
        h.crash(&target, Step::Moved, 1);
        let held = tree(&h.held());
        let id = h.held().file_name().unwrap().to_owned();
        let note = h.0.join("store").join(id).with_extension("note");
        let text = fs::read_to_string(&note).unwrap();
        let digest = text.lines().nth(5).unwrap();
        fs::write(&note, text.replace(digest, &damage(digest))).unwrap();
        let left = h.store().leftovers().unwrap();
        assert_eq!(
            (left.jobs.len(), left.lost.len()),
            if n == 3 { (1, 0) } else { (0, 1) }
        );
        for job in left.jobs {
            // Only the number of Cargo's marker is wrong.
            assert!(h.store().finish(job).is_err());
        }
        assert!(tree(&h.held()) == held, "{n}");
    }
}

fn attach(to: &Path) {
    fs::write(attached(to), "my notes").unwrap();
}

/// Data that belongs to a file or folder, and that no list of a folder shows.
fn attached(to: &Path) -> PathBuf {
    // Without the `\` at the end that joining nothing leaves.
    let to: PathBuf = to.components().collect();
    PathBuf::from(format!("{}:notes.txt", to.display()))
}

#[test]
fn what_is_attached_to_a_folder_or_file_survives() {
    for inside in ["", "left", INDEX] {
        // After the preview.
        let (h, modules) = Home::site();
        let seen = h.see(&modules).unwrap();
        attach(&modules.join(inside));
        // For a file, the preview doesn't fit any more.
        let done = h.clear_seen(&seen);
        assert_eq!(done.is_ok(), inside != INDEX, "{inside}: {done:?}");
        let kept = attached(&modules.join(inside));
        assert_eq!(fs::read(kept).unwrap(), b"my notes", "{inside}");
        h.store_is_empty();

        // After an interruption.
        let (h, modules) = Home::site();
        h.crash(&modules, Step::Deleting, 1);
        attach(&h.held().join(inside));
        let kept = h.settle(|s, job| s.finish(job)).unwrap();
        let is_told = |k: &PathBuf| fs::read(attached(k)).is_ok_and(|n| n == b"my notes");
        assert_eq!(kept.iter().filter(|k| is_told(k)).count(), 1, "{kept:?}");
        h.store_is_empty();

        // With a folder of the same name that is there again.
        let (h, modules) = Home::site();
        h.crash(&modules, Step::Returned, 1);
        attach(&h.held().join(inside));
        fs::create_dir_all(modules.join("left")).unwrap();
        h.settle(|s, job| s.put_back(&job)).unwrap();
        let aside = |p: &str| modules.parent().unwrap().join(p);
        let places = match inside {
            "" => aside("node_modules (kept 1)"),
            "left" => aside(r"node_modules\left (kept 1)"),
            _ => modules.join(INDEX),
        };
        assert_eq!(fs::read(attached(&places)).unwrap(), b"my notes");
        assert!(modules.join(INDEX).exists());
        h.store_is_empty();
    }
}

/// As with pnpm and uv, where a file has one more name in their store.
#[test]
fn a_file_that_is_read_by_its_other_name_stops_nothing() {
    for share in [FILE_SHARE_READ, FILE_SHARE_READ | FILE_SHARE_DELETE] {
        let (h, modules) = Home::site();
        let store = h.0.join("store.js");
        fs::hard_link(modules.join(INDEX), &store).unwrap();
        let reading = (OpenOptions::new().read(true).share_mode(share).open(&store)).unwrap();
        let seen = h.see(&modules).unwrap();
        assert!(h.clear_seen(&seen).unwrap().kept.is_empty());
        assert!(!modules.join(INDEX).exists());
        drop(reading);
        assert_eq!(fs::read(&store).unwrap().len(), BIG);
        h.store_is_empty();
    }
}

/// Windows allows names that no text can hold.
#[test]
fn odd_names_go_back_too() {
    let odd = OsString::from_wide(&[0x61, 0xD800, 0x62]);
    for step in [Step::Moved, Step::Deleting] {
        let (h, modules) = Home::site();
        h.crash(&modules, step, 1);
        fs::write(h.held().join("left").join(&odd), "mine").unwrap();
        h.settle(|s, job| match job.deleting {
            true => s.finish(job).map(drop),
            false => s.put_back(&job),
        })
        .unwrap();
        let back = modules.join("left").join(&odd);
        assert_eq!(fs::read(back).unwrap(), b"mine");
        h.store_is_empty();
    }
    for path in [Path::new(r"C:\a\b"), Path::new(&odd)] {
        assert_eq!(from_text(&text(path)).unwrap(), path);
    }
    assert_eq!(from_text("?12"), None);
    assert_eq!(from_text("?00zz"), None);
}

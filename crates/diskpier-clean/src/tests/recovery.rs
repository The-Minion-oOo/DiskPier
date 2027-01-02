//! What happens to files that somebody saves or changes while a clearing is interrupted.

use super::{safety::age, *};
use std::os::windows::fs::{FileTimesExt, MetadataExt};

const LATE: &[u8] = b"saved after interruption";
/// The one big file in the made-up project that goes.
const BUILT: &str = r"debug\deps\a.rlib";

impl Home {
    /// Goes on with what was interrupted, and dies again at some step.
    fn crash_again(&self, when: Step, mut nth: usize) {
        let mut job = self.job();
        let die = panic::AssertUnwindSafe(|| {
            self.store().complete(&mut job, None, &mut |s| {
                nth -= usize::from(s == when);
                match nth {
                    0 => panic::resume_unwind(Box::new("power cut")),
                    _ => Ok(()),
                }
            })
        });
        assert!(panic::catch_unwind(die).is_err(), "never got to {when:?}");
    }
    fn held_list(&self) -> PathBuf {
        let id = self.held().file_name().unwrap().to_owned();
        self.0.join("store").join(id).with_extension("list")
    }
}

/// The same as `tree`, for a folder that can be gone.
fn there(top: &Path) -> Tree {
    match top.exists() {
        true => tree(top),
        false => Tree::new(),
    }
}

/// Only says where two of them differ, because the files are big.
fn same(left: &Tree, right: &Tree, about: &str) {
    let names = |a: &Tree, b: &Tree| -> Vec<String> {
        let other = a.iter().filter(|(k, v)| b.get(*k) != Some(*v));
        other
            .map(|(k, v)| format!("{k}, {} bytes", v.len()))
            .collect()
    };
    let (more, fewer) = (names(left, right), names(right, left));
    assert!(
        left == right,
        "{about}: has {more:#?}, should have {fewer:#?}"
    );
}

/// Makes a file with the same dates as another one.
pub fn same_dates(file: &Path, as_this: &fs::Metadata) {
    let times = fs::FileTimes::new()
        .set_created(as_this.created().unwrap())
        .set_modified(as_this.modified().unwrap());
    let file = OpenOptions::new().write(true).open(file).unwrap();
    file.set_times(times).unwrap();
}

/// Before deleting begins, a clearing can be undone, so nothing else has to be decided.
#[test]
fn a_file_saved_before_deleting_begins_is_refused_and_put_back() {
    for step in [Step::Moved, Step::Returning, Step::Returned, Step::Listing] {
        let (h, target) = Home::project();
        let mut whole = tree(&target);
        h.crash(&target, step, 1);
        fs::write(h.held().join("new-project-notes.txt"), LATE).unwrap();
        let (held, back) = (tree(&h.held()), there(&target));
        let job = h.job();
        assert!(!job.deleting && job.can_finish());
        assert!(h.store().finish(job).is_err(), "{step:?}");
        same(&tree(&h.held()), &held, &format!("{step:?}"));
        same(&there(&target), &back, &format!("{step:?}"));
        h.settle(|s, job| s.put_back(&job)).unwrap();
        whole.insert("new-project-notes.txt".into(), LATE.to_vec());
        same(&tree(&target), &whole, &format!("{step:?}"));
        h.store_is_empty();
    }
}

#[test]
fn finishing_deletes_only_what_was_agreed_to() {
    type Change = fn(&Path);
    type Files = &'static [(&'static str, &'static [u8])];
    // What somebody does to the folder, and what has to be there afterwards.
    let changes: [(&str, Change, Files); 8] = [
        ("nothing", |_| {}, &[]),
        (
            "a new file",
            |held| fs::write(held.join("new-project-notes.txt"), LATE).unwrap(),
            &[("new-project-notes.txt", LATE)],
        ),
        (
            "a new file among the old ones",
            |held| fs::write(held.join(r"debug\deps\late.d"), LATE).unwrap(),
            &[(r"debug\deps\late.d", LATE)],
        ),
        (
            "a new folder",
            |held| {
                fs::create_dir_all(held.join(r"mine\deeper")).unwrap();
                fs::write(held.join(r"mine\deeper\a.txt"), LATE).unwrap();
                fs::write(held.join(r"mine\b.txt"), "b").unwrap();
            },
            &[
                ("mine", b"folder"),
                (r"mine\b.txt", b"b"),
                (r"mine\deeper", b"folder"),
                (r"mine\deeper\a.txt", LATE),
            ],
        ),
        (
            "a changed file",
            |held| fs::write(held.join(BUILT), LATE).unwrap(),
            &[(BUILT, LATE)],
        ),
        (
            "another file with the same name, size and dates",
            |held| {
                let file = held.join(BUILT);
                let old = fs::metadata(&file).unwrap();
                let new = held.parent().unwrap().parent().unwrap().join("new");
                fs::write(&new, vec![9u8; old.len() as usize]).unwrap();
                same_dates(&new, &old);
                fs::rename(&new, &file).unwrap();
            },
            &[(BUILT, &[9u8; BIG])],
        ),
        (
            "another folder with the same name",
            |held| {
                fs::rename(held.join(r"debug\deps"), held.join(r"debug\old")).unwrap();
                fs::create_dir(held.join(r"debug\deps")).unwrap();
                fs::write(held.join(r"debug\deps\a.rlib"), LATE).unwrap();
            },
            &[
                // There is a folder with that name already, for the person's own key.
                (r"debug\deps (kept 1)", b"folder"),
                (r"debug\deps (kept 1)\a.rlib", LATE),
                (r"debug\old", b"folder"),
                (r"debug\old\a.rlib", &[7u8; BIG]),
            ],
        ),
        (
            "the person's own things, saved there once more",
            |held| fs::write(held.join("notes.txt"), LATE).unwrap(),
            &[("notes.txt (kept 1)", LATE)],
        ),
    ];
    // Right after the note says so, and with some files gone already.
    for (step, nth) in [
        (Step::Deleting, 1),
        (Step::Removing, 1),
        (Step::Removing, 6),
    ] {
        at_once(&changes, |(what, change, stays)| {
            let about = format!("{what}, {step:?} {nth}");
            let (h, target) = Home::project();
            h.crash(&target, step, nth);
            let held = h.held();
            assert!(held.join(BUILT).exists(), "{about}");
            assert_eq!(held.join(".rustc_info.json").exists(), nth == 1, "{about}");
            change(&held);
            let job = h.job();
            assert!(job.deleting && job.can_finish(), "{about}");
            let known = job.mine.len();
            let kept = h.store().finish(job).unwrap();
            let mut want = only_mine();
            want.extend(stays.iter().map(|(p, d)| ((*p).to_owned(), d.to_vec())));
            same(&tree(&target), &want, &about);
            // Each of them is named, after the ones that were known.
            let late: Vec<_> = kept[known..].iter().collect();
            assert!(late.iter().all(|p| p.exists()), "{about}: {late:?}");
            assert_eq!(late.is_empty(), stays.is_empty(), "{about}: {late:?}");
            h.store_is_empty();
            // A file that wasn't deleted isn't space that came back.
            let history = h.history();
            assert_eq!(history.len(), 1, "{about}");
            // It can also be there under another name.
            let is_it = |(place, data): &(&str, &[u8])| *place == BUILT || data.len() == BIG;
            let gone = !stays.iter().any(is_it);
            assert_eq!(history[0].bytes >= BIG as u64, gone, "{about}: {history:?}");
        });
    }
}

/// A junction in place of a folder that was agreed to leads to somebody's files.
#[test]
fn finishing_never_follows_a_link_that_was_swapped_in() {
    let (h, target) = Home::project();
    h.put(r"me\photos\one.png", "my picture");
    h.crash(&target, Step::Removing, 1);
    let (deps, photos) = (h.held().join(r"debug\deps"), h.0.join(r"me\photos"));
    fs::rename(&deps, h.0.join("moved")).unwrap();
    h.link(&deps, &photos);
    h.settle(|s, job| s.finish(job)).unwrap();
    assert_eq!(fs::read(photos.join("one.png")).unwrap(), b"my picture");
    assert!(h.0.join(r"moved\a.rlib").exists());
    h.store_is_empty();

    // The whole folder was swapped.
    let (h, target) = Home::project();
    h.crash(&target, Step::Removing, 1);
    let held = h.held();
    fs::rename(&held, h.0.join("moved")).unwrap();
    fs::create_dir(&held).unwrap();
    fs::write(held.join("mine.txt"), LATE).unwrap();
    assert!(h.settle(|s, job| s.finish(job)).is_err());
    assert_eq!(fs::read(held.join("mine.txt")).unwrap(), LATE);
}

/// It happens again and again, and something is saved each time.
#[test]
fn recovery_can_be_interrupted_as_well() {
    let crashes = [
        (Step::Deleting, 1),
        (Step::Removing, 1),
        (Step::Removing, 3),
        (Step::Returning, 1),
        (Step::Returning, 5),
    ];
    at_once(&crashes, |&(again, nth)| {
        let (h, target) = Home::project();
        h.crash(&target, Step::Removing, 2);
        fs::write(h.held().join("first.txt"), LATE).unwrap();
        h.crash_again(again, nth);
        fs::write(h.held().join("second.txt"), "second").unwrap();
        h.crash_again(Step::Deleting, 1);
        fs::write(h.held().join("third.txt"), "third").unwrap();
        let kept = h.settle(|s, job| s.finish(job)).unwrap();
        for late in ["first.txt", "second.txt", "third.txt"] {
            let named = kept.iter().filter(|k| **k == target.join(late)).count();
            assert_eq!(named, 1, "{late}: {kept:?}");
        }
        let mut want = only_mine();
        for (path, data) in [
            ("first.txt", LATE),
            ("second.txt", b"second"),
            ("third.txt", b"third"),
        ] {
            want.insert(path.into(), data.to_vec());
        }
        same(&tree(&target), &want, &format!("{again:?} {nth}"));
        h.store_is_empty();
        assert_eq!(h.history().len(), 1);
    });
}

/// Saved while DiskPier is deleting, without any crash.
#[test]
fn what_appears_while_it_deletes_goes_back() {
    let (h, target) = Home::project();
    let mut left = 4;
    let done = h.meddle(&target, Step::Removing, || {
        left -= 1;
        if left == 0 {
            fs::write(h.held().join(r"release\deps\late.txt"), LATE)?;
            fs::write(h.held().join(BUILT), LATE)?;
        }
        Ok(())
    });
    let done = done.unwrap();
    let mut want = only_mine();
    want.extend([
        (r"release\deps".into(), b"folder".to_vec()),
        (r"release\deps\late.txt".into(), LATE.to_vec()),
        (BUILT.into(), LATE.to_vec()),
    ]);
    same(&tree(&target), &want, "");
    assert!(done.kept.contains(&target.join(BUILT)), "{:?}", done.kept);
    assert!(
        done.bytes < BIG as u64,
        "it counts a file that is still there"
    );
    assert_eq!(h.history()[0].bytes, done.bytes);
    h.store_is_empty();

    // Somebody never stops. Then DiskPier does, and nothing of theirs is gone.
    let (h, target) = Home::project();
    let mut n = 0;
    let seen = h.see(&target).unwrap();
    let mut begun = false;
    let done = h.run(&seen, SOON, &mut |s| {
        begun |= s == Step::Deleting;
        if begun && matches!(s, Step::Removing | Step::Returning) {
            n += 1;
            fs::write(h.held().join(format!("{n}.txt")), LATE)?;
        }
        Ok(())
    });
    assert!(matches!(done, Err(Skip::Unfinished(_))), "{done:?}");
    for i in 1..=n {
        let name = format!("{i}.txt");
        let there = [target.join(&name), h.held().join(&name)];
        assert!(
            there.iter().any(|p| fs::read(p).is_ok_and(|d| d == LATE)),
            "{name}"
        );
    }
}

/// The list is missing, as in notes from before there was one, or it is damaged.
#[test]
fn without_its_list_nothing_else_is_deleted() {
    for damage in [
        (|list| fs::remove_file(list).unwrap()) as fn(&Path),
        |list| fs::write(list, "").unwrap(),
        |list| {
            let raw = fs::read(list).unwrap();
            fs::write(list, &raw[..raw.len() - 16]).unwrap();
        },
        |list| {
            let mut raw = fs::read(list).unwrap();
            raw[40] ^= 1;
            fs::write(list, raw).unwrap();
        },
    ] {
        let (h, target) = Home::project();
        h.crash(&target, Step::Removing, 3);
        fs::write(h.held().join("late.txt"), LATE).unwrap();
        damage(&h.held_list());
        let held = tree(&h.held());
        let job = h.job();
        assert!(job.deleting && !job.can_finish());
        assert!(h.store().put_back(&job).is_err());
        let e = h.store().finish(job).unwrap_err().to_string();
        assert!(e.contains("put back"), "{e}");
        same(&tree(&h.held()), &held, "");
        // What is left goes back to where it was, and nothing is claimed about the rest.
        h.settle(|s, job| s.put_back_rest(&job)).unwrap();
        let mut want = only_mine();
        want.extend(held);
        same(&tree(&target), &want, "");
        h.store_is_empty();
        assert_eq!(h.history(), []);
    }
    // While it can be finished, that is the way.
    let (h, target) = Home::project();
    h.crash(&target, Step::Removing, 3);
    assert!(h.settle(|s, job| s.put_back_rest(&job)).is_err());
}

/// DiskPier is for full drives, so the list may not fit. Clearing still works, and after a
/// crash nothing else is deleted.
#[test]
fn a_list_that_does_not_fit_on_the_drive() {
    let (h, target) = Home::project();
    let seen = h.see(&target).unwrap();
    let mut hook = |s| match s {
        Step::Listing => Err(io::ErrorKind::StorageFull.into()),
        _ => Ok(()),
    };
    h.run(&seen, SOON, &mut hook).unwrap();
    same(&tree(&target), &only_mine(), "");
    h.store_is_empty();

    let (h, target) = Home::project();
    let seen = h.see(&target).unwrap();
    let mut hook = |s| match s {
        Step::Listing => Err(io::ErrorKind::StorageFull.into()),
        Step::Removing => panic::resume_unwind(Box::new("power cut")),
        _ => Ok(()),
    };
    let die = panic::AssertUnwindSafe(|| h.run(&seen, SOON, &mut hook));
    assert!(panic::catch_unwind(die).is_err());
    assert!(!h.job().can_finish());
    h.settle(|s, job| s.put_back_rest(&job)).unwrap();
    assert!(target.join(BUILT).exists());

    // Any other trouble puts everything back.
    let (h, target) = Home::project();
    let before = tree(&target);
    let done = h.meddle(&target, Step::Listing, || {
        Err(io::Error::other("disk trouble"))
    });
    assert!(matches!(done, Err(Skip::Failed(_))), "{done:?}");
    same(&tree(&target), &before, "");
    h.store_is_empty();
}

/// Tools give one file several names, and Windows is late to tell about the others.
#[test]
fn files_with_two_names_go_completely() {
    let (h, target) = Home::project();
    for n in 0..20 {
        let (a, b) = (
            format!(r"debug\deps\x{n}.rlib"),
            format!(r"debug\libx{n}.rlib"),
        );
        h.put(&format!(r"me\Codex\a\target\{a}"), "one");
        h.put(&format!(r"me\Codex\a\target\debug\deps\x{n}.d"), "x:");
        fs::hard_link(target.join(&a), target.join(&b)).unwrap();
        fs::write(target.join(&a), "two, and longer").unwrap();
    }
    age(&target);
    let seen = h.look(&target).unwrap();
    h.clear_looked(&seen).unwrap();
    same(&tree(&target), &only_mine(), "");
    h.store_is_empty();
}

/// Somebody is writing to a file right when it would go.
#[test]
fn a_file_that_is_being_written_is_not_deleted() {
    let (h, target) = Home::project();
    let mut open = None;
    let done = h.meddle(&target, Step::Deleting, || {
        let file = OpenOptions::new().append(true).open(h.held().join(BUILT))?;
        open = Some(file);
        Ok(())
    });
    assert!(matches!(done, Err(Skip::Unfinished(_))), "{done:?}");
    io::Write::write_all(open.as_mut().unwrap(), LATE).unwrap();
    drop(open);
    let kept = h.settle(|s, job| s.finish(job)).unwrap();
    assert!(kept.contains(&target.join(BUILT)));
    let left = fs::read(target.join(BUILT)).unwrap();
    assert_eq!((left.len(), &left[BIG..]), (BIG + LATE.len(), LATE));
    assert!(fs::metadata(target.join(BUILT)).unwrap().file_size() > BIG as u64);
}

/// One section is gone although no space came back, and a log is open in the other one.
#[test]
fn a_part_that_went_is_told_even_if_its_space_is_shared() {
    let h = Home::new();
    let top = h.0.join(r"me\AppData\Local\npm-cache");
    let goes = r"_cacache\content-v2\sha512\0a\1b\0123456789abcdef";
    let log = r"_logs\2026-01-01T00_00_00_000Z-debug-0.log";
    for name in [goes, log] {
        h.put(
            &format!(r"me\AppData\Local\npm-cache\{name}"),
            vec![7u8; BIG],
        );
    }
    fs::hard_link(top.join(goes), h.0.join(r"me\elsewhere")).unwrap();
    age(&top);
    let seen = h.look(&top).unwrap();
    let open = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(top.join(log));
    let done = h.clear_looked(&seen).unwrap();
    drop(open);
    let how: Vec<_> = done.sections.iter().map(|s| s.progress).collect();
    assert_eq!(how, [Progress::Cleared, Progress::Stopped]);
    assert!(matches!(done.problem, Some(Skip::Open)));
    assert!(done.bytes == 0 && done.shared >= BIG as u64, "{done:?}");
    assert!(!top.join(goes).exists() && top.join(log).exists());
    assert_eq!(fs::read(h.0.join(r"me\elsewhere")).unwrap(), vec![7u8; BIG]);
    let history = h.history();
    assert_eq!((history[0].places, history[0].bytes), (1, 0));
}

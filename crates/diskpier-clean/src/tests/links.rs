//! Files with several names. Their space comes back with the last one and not before, so what
//! DiskPier tells is compared with what is really left on the drive.

use std::hash::{DefaultHasher, Hash, Hasher};

use super::{recovery::same_dates, *};

const LARGE: u64 = BIG as u64;
const FILE: &str = r"left\index.js";

/// A project, its packages, and the space and size of what is in there beside [`FILE`].
fn site() -> (Home, PathBuf, (u64, u64)) {
    let (h, packages) = Home::site();
    let seen = h.see(&packages).unwrap();
    let rest = (seen.item.bytes - LARGE, seen.size - LARGE);
    (h, packages, rest)
}

fn told(h: &Home, done: &Cleared, want: (u64, u64, u64)) {
    let about = format!("{done:?}");
    assert_eq!((done.bytes, done.shared, done.size), want, "{about}");
    let sections: u64 = done.sections.iter().map(|s| s.bytes).sum();
    assert_eq!(sections, done.bytes, "{about}");
    // Read from the drive again, so a restart shows the same.
    let history: u64 = h.history().iter().map(|e| e.bytes).sum();
    assert_eq!(history, done.bytes, "{about}");
}

fn has(path: &Path, byte: u8) -> bool {
    fs::read(path).is_ok_and(|data| data == vec![byte; BIG])
}

/// Each of these happens after the last check, when nobody can be asked any more.
#[test]
fn what_stays_at_the_last_moment_is_not_counted_as_freed() {
    type Names<'a> = (&'a Path, &'a Path, &'a Path);
    struct Case {
        what: &'static str,
        /// Whether the file has a second name in the folder, and one outside of it.
        names: (bool, bool),
        change: fn(Names),
        /// What is in the file, the second name and the one outside afterwards.
        stays: [Option<u8>; 3],
        /// Whether its space came back, and whether it's still used elsewhere.
        counts: (bool, bool),
        left: bool,
    }
    let edit: fn(Names) = |(file, ..)| fs::write(file, vec![8u8; BIG]).unwrap();
    let case = |what, names, change, stays, counts, left| Case {
        what,
        names,
        change,
        stays,
        counts,
        left,
    };
    let (none, new) = ([None; 3], Some(8));
    let cases = [
        case(
            "one name",
            (false, false),
            |_| (),
            none,
            (true, false),
            false,
        ),
        case(
            "both names go",
            (true, false),
            |_| (),
            none,
            (true, false),
            false,
        ),
        case(
            "one name outside",
            (false, true),
            |_| (),
            [None, None, Some(7)],
            (false, true),
            false,
        ),
        case(
            "two inside and one outside",
            (true, true),
            |_| (),
            [None, None, Some(7)],
            (false, true),
            false,
        ),
        case(
            "edited",
            (false, false),
            edit,
            [new, None, None],
            (false, false),
            true,
        ),
        case(
            "edited, with a second name",
            (true, false),
            edit,
            [new, new, None],
            (false, false),
            true,
        ),
        case(
            "edited, with a name outside",
            (false, true),
            edit,
            [new, None, new],
            (false, false),
            true,
        ),
        // The first name goes, because the other one keeps what was written. The last one stays.
        case(
            "edited with its dates put back, with a second name",
            (true, false),
            |(file, ..)| {
                let old = fs::metadata(file).unwrap();
                fs::write(file, vec![8u8; BIG]).unwrap();
                same_dates(file, &old);
            },
            [None, new, None],
            (false, false),
            true,
        ),
        case(
            "a new name outside",
            (false, false),
            |(file, _, outside)| fs::hard_link(file, outside).unwrap(),
            [None, None, Some(7)],
            (false, true),
            false,
        ),
        case(
            "a new name outside beside two",
            (true, false),
            |(file, _, outside)| fs::hard_link(file, outside).unwrap(),
            [None, None, Some(7)],
            (false, true),
            false,
        ),
    ];
    at_once(&cases, |case| {
        let (h, packages, rest) = site();
        let (file, second) = (packages.join(FILE), packages.join(r"left\second.js"));
        let outside = h.0.join("outside.js");
        if case.names.0 {
            fs::hard_link(&file, &second).unwrap();
        }
        if case.names.1 {
            fs::hard_link(&file, &outside).unwrap();
        }
        let done = h.meddle(&packages, Step::Checked, || {
            (case.change)((&file, &second, &outside));
            Ok(())
        });
        let done = done.unwrap_or_else(|e| panic!("{}: {e}", case.what));
        for (path, want) in [&file, &second, &outside].into_iter().zip(case.stays) {
            let right = want.map_or(!path.exists(), |byte| has(path, byte));
            assert!(right, "{}: {}", case.what, path.display());
        }
        let of = |yes| if yes { LARGE } else { 0 };
        let (back, shared) = (of(case.counts.0), of(case.counts.1));
        told(&h, &done, (rest.0 + back, shared, rest.1 + back + shared));
        assert_eq!(done.left, of(case.left), "{}", case.what);
        h.store_is_empty();
    });
}

/// Another program puts a new file in place of one of two names. The old file is gone then.
#[test]
fn a_replaced_name_counts_for_the_file_that_went() {
    let (h, packages, rest) = site();
    let (file, second) = (packages.join(FILE), packages.join(r"left\second.js"));
    fs::hard_link(&file, &second).unwrap();
    h.put("new.js", vec![8u8; BIG]);
    let change = || fs::rename(h.0.join("new.js"), &file);
    let done = h.meddle(&packages, Step::Checked, change).unwrap();
    assert!(has(&file, 8), "the new one stays");
    // Nobody can tell whether the old one was changed as well, so it may stay too.
    let went = if second.exists() { 0 } else { LARGE };
    told(&h, &done, (rest.0 + went, 0, rest.1 + went));
    assert_eq!(done.left, 2 * LARGE - went);
}

/// Names that come and go between the preview and the click.
#[test]
fn names_from_after_the_preview_are_counted_as_they_are() {
    let (h, packages, rest) = site();
    let outside = h.0.join("outside.js");
    let seen = h.see(&packages).unwrap();
    assert_eq!((seen.item.bytes, seen.shared), (rest.0 + LARGE, 0));
    fs::hard_link(packages.join(FILE), &outside).unwrap();
    let done = h.clear_seen(&seen).unwrap();
    assert!(has(&outside, 7));
    told(&h, &done, (rest.0, LARGE, rest.1 + LARGE));

    let (h, packages, rest) = site();
    let outside = h.0.join("outside.js");
    fs::hard_link(packages.join(FILE), &outside).unwrap();
    let seen = h.see(&packages).unwrap();
    assert_eq!((seen.item.bytes, seen.shared), (rest.0, LARGE));
    fs::remove_file(&outside).unwrap();
    // For Windows that changed the file, and an edit with its dates put back looks the same.
    // So it stays, and isn't counted.
    let done = h.clear_seen(&seen).unwrap();
    assert!(has(&packages.join(FILE), 7));
    told(&h, &done, (rest.0, 0, rest.1));
    assert_eq!(done.left, LARGE);
}

/// An ordinary file and one with two names in the same folder, and only one of them changes.
#[test]
fn ordinary_and_linked_files_are_told_apart() {
    for edited in ["own.js", "index.js"] {
        let (h, packages, rest) = site();
        let big = 3 * BIG;
        h.put(r"me\Codex\a\node_modules\left\own.js", vec![6u8; big]);
        fs::hard_link(packages.join(FILE), packages.join(r"left\second.js")).unwrap();
        let path = packages.join("left").join(edited);
        let change = || fs::write(&path, vec![8u8; BIG]);
        let done = h.meddle(&packages, Step::Checked, change).unwrap();
        assert!(has(&path, 8));
        let went = if edited == "own.js" {
            LARGE
        } else {
            big as u64
        };
        told(&h, &done, (rest.0 + went, 0, rest.1 + went));
    }
}

/// An npm cache whose two sections share a file.
fn sections() -> (Home, PathBuf, [PathBuf; 2]) {
    let h = Home::new();
    let cache = h.0.join(r"me\AppData\Local\npm-cache");
    let files = [
        r"_cacache\content-v2\sha512\0a\1b\0123456789abcdef",
        r"_logs\2026-01-01T00_00_00_000Z-debug-0.log",
    ]
    .map(|f| cache.join(f));
    h.put(files[0].to_str().unwrap(), vec![7u8; BIG]);
    fs::create_dir_all(files[1].parent().unwrap()).unwrap();
    fs::hard_link(&files[0], &files[1]).unwrap();
    (h, cache, files)
}

#[test]
fn a_file_of_two_sections_counts_once_the_second_is_gone() {
    let parts = |done: &Cleared| -> Vec<_> {
        let all = done.sections.iter();
        all.map(|s| (s.progress, s.bytes)).collect()
    };
    let (h, cache, _) = sections();
    let done = h.clear(&cache).unwrap();
    told(&h, &done, (LARGE, 0, LARGE));
    let cleared = Progress::Cleared;
    assert_eq!(parts(&done), [(cleared, 0), (cleared, LARGE)]);

    // Something has the second section open, so the file is still there.
    let (h, cache, files) = sections();
    let log = files[1].with_file_name("2026-01-02T00_00_00_000Z-debug-0.log");
    h.put(log.to_str().unwrap(), "x");
    let open = OpenOptions::new().read(true).share_mode(1).open(&log);
    let done = h.clear(&cache).unwrap();
    drop(open.unwrap());
    assert!(matches!(done.problem, Some(Skip::Open)), "{done:?}");
    assert_eq!(parts(&done)[0], (cleared, 0));
    assert_eq!((done.bytes, done.shared, done.size), (0, LARGE, LARGE));
    assert!(!files[0].exists() && has(&files[1], 7));
    assert_eq!(h.history()[0].bytes, 0);
    // The next time it's the last name.
    h.put(files[0].to_str().unwrap(), "small");
    let seen = h.see(&cache).unwrap();
    let all = seen.item.bytes;
    assert!(seen.shared == 0 && all >= LARGE);
    assert_eq!(h.clear_seen(&seen).unwrap().bytes, all);
    assert_eq!(h.history().iter().map(|e| e.bytes).sum::<u64>(), all);

    // It changes once the first section is gone.
    let (h, cache, files) = sections();
    let mut left = 2;
    let done = h.meddle(&cache, Step::Noted, || {
        left -= 1;
        match left {
            0 => fs::write(&files[1], vec![8u8; BIG]),
            _ => Ok(()),
        }
    });
    let done = done.unwrap();
    assert!(!files[0].exists() && has(&files[1], 8));
    assert_eq!(done.bytes, 0, "{done:?}");
    assert_eq!(h.history()[0].bytes, 0);
}

/// Two folders that were chosen together share a file, and it may have a third name.
#[test]
fn a_file_of_several_folders_counts_once() {
    for (outside, blocked) in [(false, false), (true, false), (false, true)] {
        let about = format!("outside {outside}, blocked {blocked}");
        let (h, packages, rest) = site();
        h.put(r"me\Codex\a\.next\cache\own.js", vec![5u8; BIG]);
        let (next, third) = (h.at(".next"), h.0.join("outside.js"));
        let own = h.see(&next).unwrap();
        fs::hard_link(packages.join(FILE), next.join(r"cache\same.js")).unwrap();
        if outside {
            fs::hard_link(packages.join(FILE), &third).unwrap();
        }
        let both = [h.see(&packages).unwrap(), h.see(&next).unwrap()];
        let (back, shared) = together(&both);
        let open = blocked.then(|| {
            let file = next.join(r"cache\own.js");
            let mut open = OpenOptions::new();
            open.read(true).share_mode(1).open(file).unwrap()
        });
        let (places, control) = (h.places(), Control::default());
        let session = Session::with(&places, &control, SOON);
        let mut store = h.store();
        store.begin();
        let mut clear = |seen| store.run(seen, &session, &mut |_| Ok(()));
        let first = clear(&both[0]).unwrap();
        let second = clear(&both[1]);
        drop(open);
        // Right after the first one, the second folder still has the file.
        assert_eq!((first.bytes, first.shared), (rest.0, LARGE), "{about}");
        let end = store.end();
        let of = |place| end.get(&place).copied().unwrap_or(0);
        drop(store);
        let freed: u64 = if blocked {
            assert!(matches!(second, Err(Skip::Open)), "{about}");
            assert_eq!(of(first.place), LARGE, "{about}");
            first.bytes
        } else {
            let second = second.unwrap();
            let last = if outside { 0 } else { LARGE };
            assert_eq!(second.bytes, own.item.bytes + last, "{about}");
            // Nothing is told twice, and it's what the preview said.
            assert_eq!(of(first.place), 0, "{about}");
            assert_eq!(of(second.place), LARGE - last, "{about}");
            assert_eq!(first.bytes + second.bytes, back, "{about}");
            assert_eq!(shared, LARGE - last, "{about}");
            first.bytes + second.bytes
        };
        assert_eq!(h.history()[0].bytes, freed, "{about}");
        assert_eq!(third.exists(), outside);
    }
}

/// Two names of one file in the packages, and one name of a file that is used elsewhere.
fn interrupted(nth: usize) -> (Home, PathBuf, u64) {
    let (h, packages, rest) = site();
    fs::hard_link(packages.join(FILE), packages.join(r"left\second.js")).unwrap();
    h.put("blob", vec![6u8; 3 * BIG]);
    fs::hard_link(h.0.join("blob"), packages.join(r"left\blob.js")).unwrap();
    h.crash(&packages, Step::Removing, nth);
    assert_eq!(h.history(), []);
    (h, packages, rest.0)
}

/// The power goes after any number of names, and finishing it tells the same in the end.
#[test]
fn an_interrupted_clearing_counts_each_file_once() {
    at_once(&[1, 2, 3, 4, 5], |nth| {
        let (h, packages, rest) = interrupted(*nth);
        h.settle(|s, job| s.finish(job)).unwrap();
        assert!(!packages.exists(), "{nth}");
        let history = h.history();
        assert_eq!(
            (history.len(), history[0].bytes),
            (1, rest + LARGE),
            "{nth}"
        );
        assert_eq!(fs::read(h.0.join("blob")).unwrap().len(), 3 * BIG);
        h.store_is_empty();
    });
}

#[test]
fn names_from_during_the_interruption_count_as_well() {
    // Only the folder was reached, so the file still has both of its names.
    let (h, _, rest) = interrupted(2);
    let outside = h.0.join("outside.js");
    fs::hard_link(h.held().join(FILE), &outside).unwrap();
    h.settle(|s, job| s.finish(job)).unwrap();
    assert!(has(&outside, 7));
    assert_eq!(h.history()[0].bytes, rest);

    // All of it is gone, but nobody had written down how much that was.
    let (h, _, rest) = interrupted(1);
    let outside = h.0.join("outside.js");
    fs::hard_link(h.held().join(FILE), &outside).unwrap();
    fs::remove_dir_all(h.held()).unwrap();
    for _ in 0..2 {
        assert!(h.store().leftovers().unwrap().jobs.is_empty());
        let history = h.history();
        assert_eq!((history.len(), history[0].bytes), (1, rest));
    }
    h.store_is_empty();
}

/// A list from before the files had numbers in it still works, and never tells too much.
#[test]
fn a_list_from_the_version_before_can_be_finished() {
    // The package's own file went before the second interruption, and nobody knows that now.
    for nth in [1, 5] {
        let (h, packages, rest) = interrupted(nth);
        let entries = fs::read_dir(h.0.join("store")).unwrap();
        let mut files = entries.map(|e| e.unwrap().path());
        let list = files.find(|p| p.extension().is_some_and(|e| e == "list"));
        let list = list.unwrap();
        let raw = fs::read(&list).unwrap();
        let raw = raw.strip_prefix(b"diskpier list 3\n").unwrap();
        let (numbers, _) = raw.as_chunks::<8>();
        let (_, numbers) = numbers.split_last().unwrap();
        let (all, _) = numbers.as_chunks::<5>();
        let all: Vec<[u64; 4]> = (all.iter())
            .map(|one| one.map(u64::from_le_bytes))
            .map(|[place, what, change, space, _]| [place, what, change, space])
            .collect();
        let mut sum = DefaultHasher::new();
        all.hash(&mut sum);
        let mut old = b"diskpier list 2\n".to_vec();
        for number in all.as_flattened().iter().chain([&sum.finish()]) {
            old.extend(number.to_le_bytes());
        }
        fs::write(&list, old).unwrap();
        h.settle(|s, job| s.finish(job)).unwrap();
        assert!(!packages.exists());
        let freed = h.history()[0].bytes;
        let known = if nth == 1 { rest } else { 0 };
        assert_eq!(freed, known + LARGE, "{nth}");
        h.store_is_empty();
    }
}

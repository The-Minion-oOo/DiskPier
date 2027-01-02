//! Every test works on made-up projects in its own new practice folder.

use std::{
    collections::BTreeMap,
    env,
    fs::{self, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    panic,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    thread,
    time::Duration,
};

use diskpier_core::{Places, verbatim};

use super::*;

mod changed;
mod git;
mod links;
mod recovery;
mod safety;

const BIG: usize = 2 << 20;
const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";
const NOW: Duration = Duration::ZERO;

/// Tests that need nothing from each other.
fn at_once<T: Sync>(cases: &[T], test: impl Fn(&T) + Sync) {
    std::thread::scope(|all| {
        for case in cases {
            all.spawn(|| test(case));
        }
    });
}

struct Home(PathBuf);

/// What runs on this PC, without the ten quiet minutes.
const SOON: Ask = Ask { quiet: NOW, ..REAL };
/// For caches that wait for a tool anywhere on the PC, such as Gradle. A test shouldn't
/// depend on what else is running. `caches_wait_for_a_tool_that_is_running` has the rest.
const ALONE: Ask = Ask {
    quiet: NOW,
    programs: || Ok(Vec::new()),
};
/// Cargo and others end names with a number like this.
const HASH: &str = "0123456789abcdef";

/// Everything below a folder: names, contents, and where links lead.
type Tree = BTreeMap<String, Vec<u8>>;

fn tree(top: &Path) -> Tree {
    let mut out = Tree::new();
    let mut folders = vec![top.to_owned()];
    while let Some(folder) = folders.pop() {
        for e in fs::read_dir(verbatim(&folder)).unwrap() {
            let e = e.unwrap();
            let path = folder.join(e.file_name());
            let kind = e.file_type().unwrap();
            let data = if kind.is_symlink() {
                fs::read_link(verbatim(&path))
                    .unwrap()
                    .to_string_lossy()
                    .as_bytes()
                    .to_vec()
            } else if kind.is_dir() {
                folders.push(path.clone());
                b"folder".to_vec()
            } else {
                fs::read(verbatim(&path)).unwrap()
            };
            out.insert(
                path.strip_prefix(top)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                data,
            );
        }
    }
    out
}

fn run(command: &mut Command) -> String {
    let done = command.output().unwrap();
    assert!(
        done.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    String::from_utf8_lossy(&done.stdout).into_owned()
}

impl Home {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "diskpier-clean-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Relaxed)
        );
        let path = env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        let real = fs::canonicalize(path).unwrap();
        let h = Self(real.to_str().unwrap().trim_start_matches(r"\\?\").into());
        h.put(PRACTICE, "");
        h
    }
    /// A made-up Rust project with a few things of the person's own in `target`.
    fn project() -> (Self, PathBuf) {
        let h = Self::new();
        h.put(r"me\Codex\a\Cargo.toml", "[package]");
        h.put(r"me\Codex\a\main.rs", "my code");
        h.put(r"me\Codex\a\.gitignore", "target\n");
        h.git(&["init", "-q"]);
        h.git(&["add", "-A"]);
        h.git(&["commit", "-qm", "one"]);
        for (f, data) in [
            ("CACHEDIR.TAG", TAG),
            (".rustc_info.json", "{}"),
            (r"debug\.fingerprint\a-0123456789abcdef\lib-a", "z"),
            (r"debug\deps\id_rsa", "my key"),
            (r"release\deps\c.d", "z"),
            (r"release\bundle\setup.exe", "my installer"),
            (r"screenshots\one.png", "my picture"),
            ("notes.txt", "my notes"),
        ] {
            h.put(&format!(r"me\Codex\a\target\{f}"), data);
        }
        h.put(r"me\Codex\a\target\debug\deps\a.rlib", vec![7u8; BIG]);
        let target = h.at("target");
        (h, target)
    }
    fn at(&self, path: &str) -> PathBuf {
        let project = self.0.join(r"me\Codex\a");
        if path.is_empty() {
            project
        } else {
            project.join(path)
        }
    }
    fn put(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = verbatim(&self.0.join(path));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fn git(&self, args: &[&str]) -> String {
        let set = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ];
        run(Command::new("git")
            .args(set)
            .arg("-C")
            .arg(self.at(""))
            .args(args))
    }
    fn link(&self, from: &Path, to: &Path) {
        run(Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(from)
            .arg(to));
    }
    fn places(&self) -> Places {
        let home = self.0.join("me");
        Places {
            local: home.join(r"AppData\Local"),
            roaming: home.join(r"AppData\Roaming"),
            system: Vec::new(),
            synced: Vec::new(),
            home,
        }
    }
    fn store(&self) -> Store {
        // Some servers that run tests only have administrators.
        Store::open(self.0.join("store"), true, Rights::Normal).unwrap()
    }
    fn check(&self, path: &Path, ask: Ask) -> Result<Preview, Skip> {
        Session::with(&self.places(), &Control::default(), ask).preview(path)
    }
    fn see(&self, path: &Path) -> Result<Preview, Skip> {
        self.check(path, SOON)
    }
    /// The same as in the app, with its ten quiet minutes.
    fn look(&self, path: &Path) -> Result<Preview, Skip> {
        self.check(
            path,
            Ask {
                quiet: QUIET,
                ..ALONE
            },
        )
    }
    fn clear_looked(&self, seen: &Preview) -> Result<Cleared, Skip> {
        let ask = Ask {
            quiet: QUIET,
            ..ALONE
        };
        self.run(seen, ask, &mut |_| Ok(()))
    }
    fn clear(&self, path: &Path) -> Result<Cleared, Skip> {
        self.clear_seen(&self.see(path)?)
    }
    fn clear_seen(&self, seen: &Preview) -> Result<Cleared, Skip> {
        self.run(seen, SOON, &mut |_| Ok(()))
    }
    fn run(&self, seen: &Preview, ask: Ask, at: Hook) -> Result<Cleared, Skip> {
        let (places, control) = (self.places(), Control::default());
        let session = Session::with(&places, &control, ask);
        self.store().run(seen, &session, at)
    }
    fn history(&self) -> Vec<Entry> {
        log::read(&self.0.join("store").join(LOG))
    }
    /// Clears, and does something at one step along the way.
    fn meddle(
        &self,
        path: &Path,
        when: Step,
        mut f: impl FnMut() -> io::Result<()>,
    ) -> Result<Cleared, Skip> {
        let seen = self.see(path).unwrap();
        let mut hook = |s| if s == when { f() } else { Ok(()) };
        self.run(&seen, SOON, &mut hook)
    }
    /// Clears, but the program dies on the spot the `nth` time it gets to a step.
    fn crash(&self, path: &Path, when: Step, mut nth: usize) {
        let die = panic::AssertUnwindSafe(|| {
            self.meddle(path, when, || {
                nth -= 1;
                if nth == 0 {
                    panic::resume_unwind(Box::new("power cut"))
                } else {
                    Ok(())
                }
            })
        });
        if let Ok(done) = panic::catch_unwind(die) {
            panic!("never got to {when:?}: {:?}", done.map(|d| d.problem));
        }
    }
    fn settle<T>(&self, f: impl FnOnce(&mut Store, Unfinished) -> T) -> T {
        let job = self.job();
        f(&mut self.store(), job)
    }
    fn job(&self) -> Unfinished {
        let mut left = self.store().leftovers().unwrap();
        assert_eq!((left.jobs.len(), left.lost.len()), (1, 0));
        left.jobs.remove(0)
    }
    /// The first folder in DiskPier's holding place.
    fn held(&self) -> PathBuf {
        fs::read_dir(self.0.join(r"store\holding"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    }
    /// A website with `left` as its only package.
    fn site() -> (Self, PathBuf) {
        let h = Self::new();
        h.put(r"me\Codex\a\package.json", "{}");
        let lock = r#"{"packages":{"node_modules/left":{"version":"1.0.0"},
            "node_modules/@org/right":{"version":"1.0.0"}}}"#;
        h.put(r"me\Codex\a\package-lock.json", lock);
        h.put(r"me\Codex\a\.gitignore", "node_modules\n.next\n");
        h.git(&["init", "-q"]);
        h.git(&["add", "-A"]);
        h.package("left", "left");
        h.put(r"me\Codex\a\node_modules\left\index.js", vec![7u8; BIG]);
        let packages = h.at("node_modules");
        (h, packages)
    }
    /// Puts a package where `folder` says in `node_modules`.
    fn package(&self, folder: &str, name: &str) {
        let about = format!(r#"{{"name":"{name}","version":"1.0.0"}}"#);
        let path = format!(r"me\Codex\a\node_modules\{folder}\package.json");
        self.put(&path, about);
    }
    /// Only the history may be left.
    fn store_is_empty(&self) {
        let mut left = tree(&self.0.join("store"));
        left.remove(LOG);
        assert!(left.keys().eq(["holding", "lock"]), "{:?}", left.keys());
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = Command::new("cmd")
            .args(["/c", "rd", "/s", "/q"])
            .arg(verbatim(&self.0))
            .output();
    }
}

/// What must be left of `target` in the made-up project.
fn only_mine() -> Tree {
    let mut out = Tree::new();
    for (path, data) in [
        ("CACHEDIR.TAG", TAG),
        ("debug", "folder"),
        (r"debug\deps", "folder"),
        (r"debug\deps\id_rsa", "my key"),
        ("notes.txt", "my notes"),
        ("release", "folder"),
        (r"release\bundle", "folder"),
        (r"release\bundle\setup.exe", "my installer"),
        ("screenshots", "folder"),
        (r"screenshots\one.png", "my picture"),
    ] {
        out.insert(path.into(), data.into());
    }
    out
}

#[test]
fn clears_build_files_and_keeps_yours() {
    let (h, target) = Home::project();
    let before = tree(&h.0);
    let seen = h.see(&target).unwrap();
    assert_eq!(tree(&h.0), before, "a preview changed something");
    let done = h.clear_seen(&seen).unwrap();
    assert_eq!(tree(&target), only_mine());
    let mut kept: Vec<_> = done
        .kept
        .iter()
        .map(|k| k.strip_prefix(&target).unwrap().to_owned())
        .collect();
    let mut told: Vec<_> = seen
        .item
        .kept
        .iter()
        .map(|k| k.path.strip_prefix(&target).unwrap().to_owned())
        .collect();
    kept.sort();
    told.sort();
    assert_eq!(kept, told, "the preview promised something else");
    h.store_is_empty();
    // Nothing else in the project changed.
    assert_eq!(h.git(&["status", "--porcelain"]), "");
    assert_eq!(fs::read(h.at("main.rs")).unwrap(), b"my code");
}

#[test]
fn a_folder_with_nothing_of_yours_goes_completely() {
    let (h, target) = Home::project();
    for f in [
        "notes.txt",
        r"debug\deps\id_rsa",
        r"release\bundle\setup.exe",
        r"screenshots\one.png",
    ] {
        fs::remove_file(target.join(f)).unwrap();
    }
    fs::remove_dir(target.join("screenshots")).unwrap();
    fs::remove_dir(target.join(r"release\bundle")).unwrap();
    assert!(h.clear(&target).unwrap().kept.is_empty());
    assert!(!target.exists());
}

#[test]
fn practice_stores_refuse_real_folders() {
    let (h, target) = Home::project();
    fs::remove_file(h.0.join(PRACTICE)).unwrap();
    let before = tree(&target);
    assert!(matches!(h.clear(&target), Err(Skip::NotPractice)));
    assert_eq!(tree(&target), before);
    // That is only for tests. The app works on real folders.
    let seen = h.see(&target).unwrap();
    let mut store = Store::open(h.0.join("store"), false, Rights::Normal).unwrap();
    let (places, control) = (h.places(), Control::default());
    let session = Session::with(&places, &control, SOON);
    store.run(&seen, &session, &mut |_| Ok(())).unwrap();
    assert_eq!(tree(&target), only_mine());
    // Its history is beside its folder, and has nothing to do with practice.
    assert_eq!(history(&h.0.join("store"), false).len(), 1);
    assert_eq!(history(&h.0.join("store"), true), []);
    assert!(matches!(h.see(&target.join("gone")), Err(Skip::Gone)));
}

#[test]
fn only_rebuildable_folders_can_be_cleared() {
    let (h, target) = Home::project();
    let before = tree(&h.0);
    for f in [h.at(""), h.at(".git"), target.join("debug"), h.0.join("me")] {
        let seen = h.see(&f);
        assert!(
            matches!(seen, Err(Skip::NotRebuildable(_))),
            "{f:?}: {seen:?}"
        );
    }
    assert_eq!(tree(&h.0), before);
    // The label is checked again when clearing, not only for the preview.
    let seen = h.see(&target).unwrap();
    h.git(&["add", "-f", "target/notes.txt"]);
    let before = tree(&target);
    let done = h.clear_seen(&seen);
    assert!(matches!(done, Err(Skip::NotRebuildable(_))));
    assert_eq!(tree(&target), before);
}

#[test]
fn links_are_never_followed() {
    let (h, target) = Home::project();
    h.put(r"precious\photo.jpg", "irreplaceable");
    let precious = h.0.join("precious");
    // Cargo's own places lose the link. One a person made elsewhere stays a link.
    let (inner, outer) = (
        r"debug\build\x-0123456789abcdef\out\link",
        r"debug\deps\link",
    );
    let script = r"me\Codex\a\target\debug\build\x-0123456789abcdef";
    h.put(&format!(r"{script}\out\y"), "");
    h.link(&target.join(inner), &precious);
    h.link(&target.join(outer), &precious);
    fs::hard_link(
        precious.join("photo.jpg"),
        target.join(r"debug\deps\b.rlib"),
    )
    .unwrap();
    h.clear(&target).unwrap();
    assert_eq!(
        fs::read(precious.join("photo.jpg")).unwrap(),
        b"irreplaceable"
    );
    assert!(!target.join(inner).exists());
    assert!(
        fs::symlink_metadata(target.join(outer))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn a_link_in_place_of_the_folder_or_above_it_is_refused() {
    let (h, target) = Home::project();
    let elsewhere = h.0.join("elsewhere");
    h.link(&elsewhere, &h.at(""));
    assert!(matches!(h.see(&elsewhere.join("target")), Err(Skip::Moved)));
    let moved = h.at("real-target");
    fs::rename(&target, &moved).unwrap();
    h.link(&target, &moved);
    let before = tree(&moved);
    assert!(h.see(&target).is_err());
    assert_eq!(tree(&moved), before);
}

#[test]
fn a_folder_swapped_after_the_preview_is_left_alone() {
    let (h, target) = Home::project();
    let seen = h.see(&target).unwrap();
    // The same contents, but another folder.
    fs::rename(&target, h.at("old")).unwrap();
    for (name, data) in tree(&h.at("old")) {
        let to = target.join(&name);
        if data == b"folder" {
            fs::create_dir_all(to).unwrap();
        } else {
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, data).unwrap();
        }
    }
    let before = tree(&target);
    assert!(matches!(h.clear_seen(&seen), Err(Skip::Moved)));
    assert_eq!(tree(&target), before);
}

#[test]
fn a_folder_swapped_at_the_last_moment_is_put_back() {
    for with_link in [false, true] {
        let (h, target) = Home::project();
        h.put(r"precious\photo.jpg", "irreplaceable");
        let old = h.at("old");
        let done = h.meddle(&target, Step::Noted, || {
            fs::rename(&target, &old)?;
            if with_link {
                h.link(&target, &h.0.join("precious"));
            } else {
                h.put(r"me\Codex\a\target\thesis.docx", "irreplaceable");
            }
            Ok(())
        });
        assert!(matches!(done, Err(Skip::Moved)), "{done:?}");
        let file = if with_link {
            "photo.jpg"
        } else {
            "thesis.docx"
        };
        assert_eq!(fs::read(target.join(file)).unwrap(), b"irreplaceable");
        assert_eq!(
            fs::read(h.0.join(r"precious\photo.jpg")).unwrap(),
            b"irreplaceable"
        );
        assert!(old.join("notes.txt").exists());
        h.store_is_empty();
    }
}

/// Notes go back to where they were, even if something swaps folders for links meanwhile.
#[test]
fn nothing_goes_back_through_a_link() {
    let (h, target) = Home::project();
    let elsewhere = h.0.join("elsewhere");
    fs::create_dir_all(elsewhere.join("target")).unwrap();
    // The project can't be renamed while things go back.
    let mut refused = 0;
    let done = h.meddle(&target, Step::Returning, || {
        refused += u32::from(fs::rename(h.at(""), h.0.join("old")).is_err());
        Ok(())
    });
    assert!(refused > 0 && done.is_ok(), "{refused} {done:?}");
    assert_eq!(fs::read(target.join("notes.txt")).unwrap(), b"my notes");

    // A link where the build folder was.
    let (h, target) = Home::project();
    let elsewhere = h.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let done = h.meddle(&target, Step::Moved, || {
        h.link(&target, &elsewhere);
        Ok(())
    });
    assert!(done.is_err(), "{done:?}");
    assert!(tree(&elsewhere).is_empty());
    // Not even an empty folder is made there.
    assert!(give_back(&h.at("notes"), &target.join(r"a\b.txt")).is_err());
    assert!(tree(&elsewhere).is_empty());
    let kept = h.at("target (kept 1)");
    assert_eq!(fs::read(kept.join("notes.txt")).unwrap(), b"my notes");
}

#[test]
fn something_saved_at_the_last_moment_is_kept() {
    let (h, target) = Home::project();
    let done = h.meddle(&target, Step::Noted, || {
        fs::write(target.join("late.txt"), "just saved")
    });
    assert!(done.unwrap().kept.contains(&target.join("late.txt")));
    assert_eq!(fs::read(target.join("late.txt")).unwrap(), b"just saved");
}

#[test]
fn a_build_that_starts_midway_loses_nothing() {
    let (h, target) = Home::project();
    let done = h.meddle(&target, Step::Moved, || {
        h.put(r"me\Codex\a\target\debug\deps\new.rlib", "new build");
        h.put(r"me\Codex\a\target\notes.txt", "newer notes");
        Ok(())
    });
    let kept = done.unwrap().kept;
    let read = |f: &str| fs::read_to_string(target.join(f)).unwrap();
    assert_eq!(read(r"debug\deps\new.rlib"), "new build");
    assert_eq!(
        (read("notes.txt"), read("notes.txt (kept 1)")),
        ("newer notes".into(), "my notes".into())
    );
    assert!(kept.contains(&target.join("notes.txt (kept 1)")));
}

#[test]
fn folders_in_use_are_skipped() {
    let (h, target) = Home::project();
    let exe = target.join(r"debug\app.exe");
    let ping = Path::new(&env::var_os("SystemRoot").unwrap()).join(r"System32\PING.EXE");
    fs::copy(ping, &exe).unwrap();
    let before = tree(&target);
    let start = |c: &mut Command| {
        c.args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };

    // A program running from it. Windows itself wouldn't mind the folder moving.
    let mut child = start(&mut Command::new(&exe));
    let running = h.see(&target);
    let found = win::running_programs().unwrap();
    let write = busy::loaded(&exe);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        matches!(running, Err(Skip::Busy(Busy::Running(_)))),
        "{running:?}"
    );
    assert!(
        found.iter().any(|p| p.file == exe) && write,
        "both ways of noticing have to work"
    );
    assert!(!busy::loaded(&exe), "it has stopped");

    // A terminal sitting in it.
    let mut child = start(Command::new("ping").current_dir(target.join("debug")));
    let sitting = h.clear(&target);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(matches!(sitting, Err(Skip::Open)), "{sitting:?}");

    // A file open in it, and a build holding Cargo's lock.
    let open = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(target.join("notes.txt"))
        .unwrap();
    assert!(matches!(h.clear(&target), Err(Skip::Open)));
    drop(open);
    assert_eq!(tree(&target), before);
    let lock = fs::File::create(target.join(r"debug\.cargo-lock")).unwrap();
    lock.lock().unwrap();
    assert!(matches!(h.see(&target), Err(Skip::Busy(Busy::Building))));
    drop(lock);

    // Something changed just now.
    let recent = h.check(&target, REAL);
    assert!(matches!(recent, Err(Skip::Busy(Busy::JustChanged(_)))));
    h.store_is_empty();
    h.clear(&target).unwrap();
}

#[test]
fn a_stop_at_any_point_can_be_undone_or_finished() {
    let steps = [
        (Step::Checked, 1),
        (Step::Noted, 1),
        (Step::Moved, 1),
        (Step::Returning, 1),
        (Step::Returning, 2),
        (Step::Returning, 4),
        (Step::Returned, 1),
        (Step::Deleting, 1),
    ];
    for undo in [true, false] {
        for (step, nth) in steps {
            let (h, target) = Home::project();
            let before = tree(&target);
            h.crash(&target, step, nth);
            // As if DiskPier was started again.
            if matches!(step, Step::Checked | Step::Noted) {
                assert!(h.store().leftovers().unwrap().jobs.is_empty());
                assert_eq!(tree(&target), before);
            } else {
                let job = h.job();
                assert_eq!((&job.path, job.deleting), (&target, step == Step::Deleting));
                if undo && !job.deleting {
                    h.store().put_back(&job).unwrap();
                    assert_eq!(tree(&target), before, "{step:?} {nth}");
                } else {
                    assert!(!job.deleting || h.store().put_back(&job).is_err());
                    let kept = h.store().finish(job).unwrap();
                    assert_eq!(tree(&target), only_mine(), "{step:?} {nth}");
                    assert_eq!(kept.len(), 4, "{step:?} {nth}: {kept:?}");
                }
            }
            h.store_is_empty();
        }
    }
}

/// A program that has a file open stops one of the moves.
#[test]
fn a_failure_partway_puts_everything_back() {
    let (h, target) = Home::project();
    let before = tree(&target);
    let mut open = None;
    let done = h.meddle(&target, Step::Moved, || {
        open = Some(
            OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(h.held().join("notes.txt"))?,
        );
        Ok(())
    });
    // The open file can't go back alone, and neither can the folder it is in.
    assert!(matches!(done, Err(Skip::Unfinished(_))), "{done:?}");
    drop(open);
    h.settle(|s, job| s.put_back(&job)).unwrap();
    assert_eq!(tree(&target), before);
    // Nothing in the way any more, so this time it is put back at once.
    let done = h.meddle(&target, Step::Returned, || {
        Err(io::Error::other("disk trouble"))
    });
    assert!(matches!(done, Err(Skip::Failed(_))), "{done:?}");
    assert_eq!(tree(&target), before);
    h.store_is_empty();
}

/// Virus scanners hold a file for a moment.
#[test]
fn a_file_held_for_a_moment_is_waited_for() {
    let (h, target) = Home::project();
    let done = h.meddle(&target, Step::Moved, || {
        let open = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(h.held().join("notes.txt"))?;
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(open);
        });
        Ok(())
    });
    done.unwrap();
    assert_eq!(tree(&target), only_mine());
}

#[test]
fn only_one_diskpier_can_clear() {
    let (h, target) = Home::project();
    let mut second = None;
    h.meddle(&target, Step::Noted, || {
        second = Some(
            Store::open(h.0.join("store"), false, Rights::Normal)
                .unwrap_err()
                .kind(),
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(second, Some(io::ErrorKind::ResourceBusy));
}

#[test]
fn putting_back_keeps_what_a_new_build_made() {
    let (h, target) = Home::project();
    h.crash(&target, Step::Moved, 1);
    h.put(r"me\Codex\a\target\debug\new.d", "new build");
    h.put(r"me\Codex\a\target\notes.txt", "newer notes");
    h.settle(|s, job| s.put_back(&job)).unwrap();
    let read = |f: &str| fs::read_to_string(target.join(f)).unwrap();
    assert_eq!(read("notes.txt"), "newer notes");
    assert_eq!(read("notes.txt (kept 1)"), "my notes");
    assert_eq!(
        (read(r"debug\new.d"), read(r"debug\deps\id_rsa")),
        ("new build".into(), "my key".into())
    );
}

#[test]
fn a_file_that_cannot_be_deleted_can_be_finished_later() {
    let (h, target) = Home::project();
    let mut open = None;
    let done = h.meddle(&target, Step::Deleting, || {
        open = Some(
            OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(h.held().join(r"debug\deps\a.rlib"))?,
        );
        Ok(())
    });
    assert!(matches!(done, Err(Skip::Unfinished(_))));
    drop(open);
    assert_eq!(h.settle(|s, job| s.finish(job)).unwrap().len(), 4);
    assert_eq!(tree(&target), only_mine());
    h.store_is_empty();
}

#[test]
fn nothing_moves_if_the_note_cannot_be_written() {
    let (h, target) = Home::project();
    let before = tree(&target);
    let store = h.0.join("store");
    let done = h.meddle(&target, Step::Checked, || {
        fs::remove_dir_all(&store)?;
        fs::write(&store, "in the way")
    });
    assert!(matches!(done, Err(Skip::Failed(_))));
    assert_eq!(tree(&target), before);
}

#[test]
fn a_damaged_note_is_reported_and_blocks_nothing_else() {
    let (h, target) = Home::project();
    h.crash(&target, Step::Returning, 2);
    let held = tree(&h.held());
    let note = h.0.join("store").join(format!(
        "{}.note",
        h.held().file_name().unwrap().to_str().unwrap()
    ));
    let good = fs::read_to_string(&note).unwrap();
    let id = good.lines().nth(3).unwrap();
    let bad = [
        String::new(),
        good[..good.len() / 2].to_owned(),
        good.replace("moving", "?"),
        good.replace("Cargo", "Output"),
        good.replace("notes.txt", r"..\..\notes.txt"),
        good.replace(id, "12"),
    ];
    for bad in bad {
        fs::write(&note, &bad).unwrap();
        let left = h.store().leftovers().unwrap();
        assert_eq!((left.jobs.len(), left.lost), (0, vec![h.held()]), "{bad}");
    }
    fs::write(&note, [0xff, 0xfe]).unwrap();
    assert_eq!(h.store().leftovers().unwrap().lost.len(), 1);
    fs::remove_file(&note).unwrap();
    assert_eq!(h.store().leftovers().unwrap().lost.len(), 1);

    // A note about some other folder can't get this one deleted.
    let other = win::identity(&h.0).unwrap().text();
    fs::write(&note, good.replace(id, &other)).unwrap();
    assert!(h.settle(|s, job| s.finish(job)).is_err());
    assert_eq!(tree(&h.held()), held);

    // One damaged note doesn't hide a good one.
    fs::write(&note, good).unwrap();
    fs::write(h.0.join(r"store\0.note"), "").unwrap();
    h.settle(|s, job| s.finish(job)).unwrap();
    assert_eq!(tree(&target), only_mine());
}

#[test]
fn read_only_and_very_long_paths() {
    let (h, target) = Home::project();
    let long = format!(r"{}\{}", vec!["deep-folder-name"; 16].join(r"\"), "x");
    h.put(&format!(r"me\Codex\a\target\debug\deps\{long}.rlib"), "z");
    h.put(&format!(r"me\Codex\a\target\mine\{long}.txt"), "mine");
    for f in [r"debug\deps\a.rlib", "notes.txt"] {
        let mut set = fs::metadata(target.join(f)).unwrap().permissions();
        set.set_readonly(true);
        fs::set_permissions(target.join(f), set).unwrap();
    }
    h.clear(&target).unwrap();
    assert_eq!(
        fs::read(verbatim(&target.join(format!(r"mine\{long}.txt")))).unwrap(),
        b"mine"
    );
    assert!(!target.join(r"debug\deps\a.rlib").exists());
    assert!(
        fs::metadata(target.join("notes.txt"))
            .unwrap()
            .permissions()
            .readonly()
    );
}

#[test]
fn only_packages_in_the_lock_file_go() {
    let (h, packages) = Home::site();
    h.package(r"@org\right", "@org/right");
    h.package(".left-a1B2c3D4", "left");
    for f in [
        r"@org\right\index.js",
        r".bin\left.cmd",
        ".package-lock.json",
        r".left-a1B2c3D4\index.js",
    ] {
        h.put(&format!(r"me\Codex\a\node_modules\{f}"), "{}");
    }
    let mine = [
        r".my-drafts\thesis.docx",
        r"@org\private\index.js",
        r"my-lib\package.json",
        "todo.txt",
    ];
    for f in mine {
        h.put(&format!(r"me\Codex\a\node_modules\{f}"), "mine");
    }
    h.clear(&packages).unwrap();
    let left = tree(&packages);
    let files: Vec<_> = left
        .iter()
        .filter(|(_, d)| *d != b"folder")
        .map(|(n, _)| &**n)
        .collect();
    assert_eq!(files, mine);
}

#[test]
fn notes_in_odd_places_are_kept() {
    let (h, target) = Home::project();
    let mine = [
        r"debug\deps\my data\a.bin",
        r"debug\deps\my notes.txt",
        r"debug\examples\my data\results.csv",
        r"doc\my handbook.md",
    ];
    for f in mine {
        h.put(&format!(r"me\Codex\a\target\{f}"), "mine");
    }
    h.put(r"me\Codex\a\target\doc\demo\index.html", "made by cargo");
    h.put(
        r"me\Codex\a\target\debug\deps\demo.long-type-1.txt",
        "made by cargo",
    );
    h.put(
        r"me\Codex\a\target\debug\deps\rustcrWT1Zj\x.o",
        "made by rustc",
    );
    h.clear(&target).unwrap();
    assert!(mine.iter().all(|f| target.join(f).exists()));
    assert_eq!(tree(&target).len(), only_mine().len() + mine.len() + 5 - 1);

    let (h, _) = Home::site();
    let next = h.at(".next");
    h.put(r"me\Codex\a\.next\cache\x.js", vec![7u8; BIG]);
    for f in ["BUILD_ID", "build-manifest.json", r"static\a.js"] {
        h.put(&format!(r"me\Codex\a\.next\{f}"), "made by next");
    }
    for f in ["my notes.txt", r"sketches\a.png"] {
        h.put(&format!(r"me\Codex\a\.next\{f}"), "mine");
    }
    h.clear(&next).unwrap();
    assert!(
        tree(&next)
            .keys()
            .eq(["my notes.txt", "sketches", r"sketches\a.png"])
    );
}

/// Node reads its files as it goes and holds none of them open.
#[test]
fn a_running_dev_server_is_noticed() {
    let (h, packages) = Home::site();
    let server = "console.log('up'); setTimeout(() => {}, 60000)";
    h.put(r"me\Codex\a\node_modules\left\server.js", server);
    h.put(r"me\Codex\a\sub\x", "");
    h.put(r"me\Codex\a-second-project\x", "");
    let full = packages.join(r"left\server.js");
    let start = |script: &Path, folder: &Path| {
        let mut c = Command::new("node");
        let mut child = c
            .arg(script)
            .current_dir(folder)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Wait until it says it is up.
        io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut [0; 2]).unwrap();
        let seen = h.see(&packages);
        child.kill().unwrap();
        child.wait().unwrap();
        seen
    };
    for (script, folder) in [
        (Path::new(r"node_modules\left\server.js"), h.at("")),
        (Path::new(r"..\node_modules\left\server.js"), h.at("sub")),
        (&full, h.0.clone()),
    ] {
        let seen = start(script, &folder);
        assert!(
            matches!(seen, Err(Skip::Busy(Busy::Working { .. }))),
            "{script:?}: {seen:?}"
        );
    }
    // Any other program that was told to use something in there.
    let wait = format!("Start-Sleep 60 # {}", full.display());
    let mut child = Command::new("powershell")
        .args(["-NoProfile", "-Command", &wait])
        .current_dir(&h.0)
        .spawn()
        .unwrap();
    let seen = h.see(&packages);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        matches!(seen, Err(Skip::Busy(Busy::Working { .. }))),
        "{seen:?}"
    );
    // A server in the project next door is no reason to wait.
    let next = h.0.join(r"me\Codex\a-second-project");
    fs::write(next.join("s.js"), server).unwrap();
    start(Path::new("s.js"), &next).unwrap();
}

#[test]
fn space_shared_with_other_folders_is_not_promised() {
    let (h, packages) = Home::site();
    h.put(r"pnpm-store\blob", vec![7u8; 8 * BIG]);
    fs::hard_link(h.0.join(r"pnpm-store\blob"), packages.join(r"left\big.js")).unwrap();
    // Two names inside the folder do come back.
    h.put(r"me\Codex\a\node_modules\left\one.js", vec![7u8; BIG]);
    fs::hard_link(packages.join(r"left\one.js"), packages.join(r"left\two.js")).unwrap();
    let seen = h.see(&packages).unwrap();
    assert_eq!(seen.shared, 8 * BIG as u64);
    let near = 2 * BIG as u64;
    assert!(
        (near..near + 50_000).contains(&seen.item.bytes),
        "{}",
        seen.item.bytes
    );
}

#[test]
fn download_caches_stay_in_place_and_lose_only_their_downloads() {
    let content = format!(r"_cacache\content-v2\sha512\0a\1b\{HASH}");
    let http = format!(r"http-v2\0\a\1\b\2\{HASH}");
    let server = format!("index.crates.io-{HASH}");
    let (krate, index, source) = (
        format!(r"cache\{server}\left-1.0.0.crate"),
        format!(r"index\{server}\config.json"),
        format!(r"src\{server}\left-1.0.0\.cargo-ok"),
    );
    let caches = [
        (
            r"npm-cache",
            vec![&*content],
            vec![r"_npx\tool.js", r"mine\a.txt"],
        ),
        (
            r"pip\cache",
            vec![&*http, r"wheels\0a\1b\left-1.0.0-py3-none-any.whl"],
            vec!["CACHEDIR.TAG", r"mine\a.txt"],
        ),
        (
            r"uv\cache",
            vec![r"archive-v0\abc\left.py", r"wheels-v5\pypi\left\1.0.0.whl"],
            vec!["CACHEDIR.TAG", r"mine\a.txt"],
        ),
        (
            r"..\..\.cargo\registry",
            vec![&*krate, &*index, &*source],
            vec!["CACHEDIR.TAG", r"mine\a.txt"],
        ),
    ];
    for (cache, parts, stays) in caches {
        let h = Home::new();
        let cache = match cache.strip_prefix(r"..\..\") {
            Some(c) => h.0.join("me").join(c),
            None => h.0.join(r"me\AppData\Local").join(cache),
        };
        let put = |f: &str, data: &[u8]| {
            let to = cache.join(f);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, data).unwrap();
        };
        parts.iter().for_each(|p| put(p, &[7; BIG]));
        stays.iter().for_each(|s| put(s, b"stays"));
        let before = win::identity(&cache).unwrap();
        // Something in what stays may be in use the whole time.
        let open = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(cache.join(stays[1]))
            .unwrap();
        h.clear(&cache).unwrap_or_else(|e| panic!("{cache:?}: {e}"));
        drop(open);
        assert_eq!(win::identity(&cache).unwrap(), before);
        let first = |p: &str| cache.join(p.split('\\').next().unwrap());
        assert!(parts.iter().all(|p| !first(p).exists()), "{cache:?}");
        assert!(stays.iter().all(|s| cache.join(s).exists()), "{cache:?}");
        h.store_is_empty();
    }
}

#[test]
fn downloads_wait_while_cargo_uses_them() {
    let h = Home::new();
    let cargo = h.0.join(r"me\.cargo");
    let registry = cargo.join("registry");
    for (part, file) in [
        ("cache", "left-1.0.0.crate"),
        ("index", "config.json"),
        ("src", r"left-1.0.0\.cargo-ok"),
    ] {
        let server = format!("index.crates.io-{HASH}");
        h.put(
            &format!(r"me\.cargo\registry\{part}\{server}\{file}"),
            vec![7; BIG],
        );
    }
    // Cargo keeps this one beside `registry`, not in it.
    let lock = fs::File::create(cargo.join(".package-cache")).unwrap();
    lock.lock().unwrap();
    let during = h.clear(&registry);
    assert!(
        matches!(during, Err(Skip::Busy(Busy::Building))),
        "{during:?}"
    );
    let source = format!(r"src\index.crates.io-{HASH}\left-1.0.0\.cargo-ok");
    assert!(registry.join(source).exists());
    drop(lock);
    h.clear(&registry).unwrap();
}

#[test]
fn a_wrong_date_far_ahead_does_not_block_for_good() {
    let (h, target) = Home::project();
    let set = |ahead| {
        let file = OpenOptions::new()
            .write(true)
            .open(target.join("notes.txt"))
            .unwrap();
        file.set_modified(std::time::SystemTime::now() + Duration::from_secs(ahead))
            .unwrap();
    };
    safety::age(&target);
    set(400 * 86_400);
    let quiet = QUIET;
    h.check(&target, Ask { quiet, ..ALONE }).unwrap();
    set(0);
    let near = h.check(&target, Ask { quiet, ..ALONE });
    assert!(matches!(near, Err(Skip::Busy(Busy::JustChanged(_)))));
}

/// Not a test of its own: the next one runs it as a separate program.
#[test]
#[ignore = "started by killed_for_real"]
fn clears_until_killed() {
    let Some(top) = env::var_os("DISKPIER_TEST_KILL") else {
        return;
    };
    // Never dropped, because the folder belongs to the test that started this.
    let h = std::mem::ManuallyDrop::new(Home(top.into()));
    let done = h.meddle(&h.at("target"), Step::Checked, || {
        fs::write(h.0.join("started"), "")
    });
    done.unwrap();
}

/// Ends a separate program at any moment, as Task Manager would. Unlike a power cut,
/// Windows still writes out what it was given.
#[test]
fn killed_for_real() {
    let (whole, undone, finished) = (AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0));
    let one = |round: u64| {
        let (h, target) = Home::project();
        for i in 0..600 {
            h.put(&format!(r"me\Codex\a\target\debug\deps\{i}.o"), "object");
        }
        let before = tree(&target);
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "tests::clears_until_killed", "--ignored"])
            .env("DISKPIER_TEST_KILL", &h.0)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        while !h.0.join("started").exists() {
            assert!(child.try_wait().unwrap().is_none(), "stopped too early");
            thread::sleep(Duration::from_micros(200));
        }
        thread::sleep(Duration::from_millis(round * 5));
        let _ = child.kill();
        child.wait().unwrap();

        let mut store = h.store();
        let left = store.leftovers().unwrap();
        assert!(left.lost.is_empty() && left.jobs.len() < 2, "{left:?}");
        for job in left.jobs {
            if job.deleting || round.is_multiple_of(2) {
                store.finish(job).unwrap();
                finished.fetch_add(1, Relaxed);
            } else {
                store.put_back(&job).unwrap();
                undone.fetch_add(1, Relaxed);
            }
        }
        drop(store);
        let after = tree(&target);
        assert!(after == before || after == only_mine(), "round {round}");
        whole.fetch_add(u32::from(after == before), Relaxed);
        h.store_is_empty();
    };
    // Four at a time, each with its own home.
    thread::scope(|s| {
        for first in 0..4 {
            let one = &one;
            s.spawn(move || (first..24).step_by(4).for_each(one));
        }
    });
    let [whole, undone, finished] = [whole, undone, finished].map(AtomicU32::into_inner);
    println!("left whole {whole}, put back {undone}, finished {finished}");
    assert!(
        finished + undone > 0,
        "never killed at an interesting moment"
    );
}

/// A full drive refuses new notes too.
#[test]
fn a_note_that_cannot_be_updated_puts_everything_back() {
    let (h, target) = Home::project();
    let before = tree(&target);
    let mut draft = PathBuf::new();
    let done = h.meddle(&target, Step::Moved, || {
        let id = h.held().file_name().unwrap().to_owned();
        draft = h.0.join("store").join(id).with_extension("draft");
        fs::create_dir(&draft)
    });
    assert!(matches!(done, Err(Skip::Failed(_))), "{done:?}");
    assert_eq!(tree(&target), before);
    fs::remove_dir(draft).unwrap();
    h.store_is_empty();
}

/// The whole thing with a real build, including one that is still going.
#[test]
fn a_real_cargo_project_builds_again() {
    let h = Home::new();
    h.put(
        r"me\Codex\a\Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
    );
    h.put(
        r"me\Codex\a\src\main.rs",
        "fn main() { println!(\"hello\") }",
    );
    h.put(r"me\Codex\a\.gitignore", "target\n");
    h.git(&["init", "-q"]);
    let target = h.at("target");
    let cargo = |what: &str| {
        // Set this to try another Cargo. 1.100 changed the layout inside.
        let program = env::var_os("DISKPIER_TEST_CARGO").unwrap_or(env!("CARGO").into());
        let mut c = Command::new(program);
        c.args([what, "--offline", "-q"])
            .current_dir(h.at(""))
            .env("CARGO_TARGET_DIR", &target);
        c
    };
    assert_eq!(run(&mut cargo("run")), "hello\n");
    run(cargo("test").stdout(Stdio::null()));
    let seen = h.see(&target).unwrap();
    assert!(seen.item.kept.is_empty(), "{:?}", seen.item.kept);
    h.clear(&target).unwrap();
    assert!(!target.exists());
    assert_eq!(run(&mut cargo("run")), "hello\n");

    h.put(
        r"me\Codex\a\build.rs",
        "fn main() { std::thread::sleep(std::time::Duration::from_secs(5)) }",
    );
    let mut build = cargo("build").spawn().unwrap();
    thread::sleep(Duration::from_secs(2));
    let during = h.see(&target);
    build.wait().unwrap();
    assert!(matches!(during, Err(Skip::Busy(_))), "{during:?}");
}

impl Home {
    /// An Android app after a build, with some things that have to stay.
    fn android() -> (Self, PathBuf) {
        let h = Self::new();
        h.put(r"me\Codex\a\build.gradle", "plugins {}");
        h.put(r"me\Codex\a\.gitignore", "build\nobj\n");
        h.put(r"me\Codex\a\Shop.csproj", "<Project/>");
        h.git(&["init", "-q"]);
        h.git(&["add", "-A"]);
        for (f, data) in [
            (r"kotlin\a.bin", "z"),
            (r"tmp\jar\MANIFEST.MF", "z"),
            (r"tmp\shots\one.png", "my picture"),
            (r"outputs\apk\app.apk", "my app"),
            (r"outputs\mapping\mapping.txt", "my mapping"),
            (r"visual-qa\home.png", "my check"),
        ] {
            h.put(&format!(r"me\Codex\a\build\{f}"), data);
        }
        let dex = r"me\Codex\a\build\intermediates\dex\debug\a.dex";
        h.put(dex, vec![7u8; BIG]);
        let build = h.at("build");
        (h, build)
    }
}

/// What must be left of `build` in the made-up app.
fn only_my_app() -> Tree {
    let mut out = Tree::new();
    for (path, data) in [
        ("outputs", "folder"),
        (r"outputs\apk", "folder"),
        (r"outputs\apk\app.apk", "my app"),
        (r"outputs\mapping", "folder"),
        (r"outputs\mapping\mapping.txt", "my mapping"),
        ("tmp", "folder"),
        (r"tmp\shots", "folder"),
        (r"tmp\shots\one.png", "my picture"),
        ("visual-qa", "folder"),
        (r"visual-qa\home.png", "my check"),
    ] {
        out.insert(path.into(), data.into());
    }
    out
}

#[test]
fn a_gradle_folder_keeps_the_app_and_everything_unknown() {
    let (h, build) = Home::android();
    h.clear(&build).unwrap();
    assert_eq!(tree(&build), only_my_app());
    h.store_is_empty();
    // Nothing worth clearing is left, so it isn't offered again.
    assert!(matches!(h.see(&build), Err(Skip::NotRebuildable(_))));
}

#[test]
fn a_gradle_folder_survives_a_crash() {
    for (when, nth) in [(Step::Moved, 1), (Step::Returning, 2), (Step::Returned, 1)] {
        let (h, build) = Home::android();
        let before = tree(&build);
        h.crash(&build, when, nth);
        h.settle(|s, job| s.put_back(&job)).unwrap();
        assert_eq!(tree(&build), before, "{when:?}");
        h.crash(&build, when, nth);
        h.settle(|s, job| s.finish(job)).unwrap();
        assert_eq!(tree(&build), only_my_app(), "{when:?}");
        h.store_is_empty();
    }
}

#[test]
fn dotnet_obj_goes_and_notes_in_it_stay() {
    let (h, _) = Home::android();
    let obj = h.at("obj");
    h.put(r"me\Codex\a\obj\project.assets.json", "{}");
    h.put(r"me\Codex\a\obj\Debug\Shop.dll", vec![7u8; BIG]);
    h.put(r"me\Codex\a\obj\notes.txt", "mine");
    h.crash(&obj, Step::Moved, 1);
    h.settle(|s, job| s.finish(job)).unwrap();
    assert!(tree(&obj).keys().eq(["notes.txt"]));
}

/// Go makes everything it downloads read-only.
#[test]
fn the_new_caches_lose_only_their_downloads() {
    let web = r#"{"source": "https://api.nuget.org/v3/index.json"}"#;
    let own = r#"{"source": "D:\\my packages"}"#;
    let caches = [
        (
            r".gradle\caches",
            ("CACHEDIR.TAG", "# created by Gradle."),
            vec![
                (r"modules-2\metadata-2.1\a.bin", ""),
                (r"9.9.4\transforms\a.bin", ""),
            ],
            vec![(r"mine\a.txt", "mine")],
        ),
        (
            r"AppData\Local\go-build",
            (
                "README",
                "This directory holds cached build artifacts from the Go build system.",
            ),
            vec![
                (r"00\0123456789abcdef-a", ""),
                (r"ff\0123456789abcdef-a", ""),
            ],
            vec![(r"fuzz\example.com\FuzzA\1", "found")],
        ),
        (
            r"go\pkg\mod",
            (r"mine\a.txt", "mine"),
            vec![(r"cache\download\v1.zip", ""), (r"github.com\a\b@v1\x", "")],
            vec![],
        ),
        (
            r".nuget\packages",
            (r"local\1.0.0\.nupkg.metadata", own),
            vec![(r"left\1.0.0\.nupkg.metadata", web)],
            vec![(r"local\1.0.0\local.dll", "mine")],
        ),
    ];
    for (cache, proof, parts, stays) in caches {
        let h = Home::new();
        let top = h.0.join("me").join(cache);
        let put = |f: &str, data: &str| h.put(&format!(r"me\{cache}\{f}"), data);
        put(proof.0, proof.1);
        for (f, data) in &parts {
            put(f, data);
            let folder = Path::new(f).parent().unwrap().to_str().unwrap();
            // Go's caches have no files that end in `.bin`.
            let big = match cache {
                r"AppData\Local\go-build" => "abcdef0123456789-d",
                r"go\pkg\mod" => "big.zip",
                _ => "big.bin",
            };
            let big = format!(r"me\{cache}\{folder}\{big}");
            h.put(&big, vec![7u8; BIG]);
            let file = h.0.join(big);
            let mut set = fs::metadata(&file).unwrap().permissions();
            set.set_readonly(true);
            fs::set_permissions(&file, set).unwrap();
        }
        stays.iter().for_each(|(f, data)| put(f, data));
        let seen = h.check(&top, ALONE);
        let seen = seen.unwrap_or_else(|e| panic!("{cache}: {e}"));
        let done = h.run(&seen, ALONE, &mut |_| Ok(()));
        done.unwrap_or_else(|e| panic!("{cache}: {e}"));
        let first = |f: &str| f.split('\\').next().unwrap().to_owned();
        for (f, _) in &parts {
            assert!(!top.join(first(f)).exists(), "{cache}: {f}");
        }
        for (f, data) in stays.iter().chain([&proof]) {
            assert_eq!(fs::read_to_string(top.join(f)).unwrap(), *data);
        }
        h.store_is_empty();
    }
}

#[test]
fn caches_wait_for_a_tool_that_is_running() {
    let program = |file: &str, command: &str| win::Program {
        file: file.into(),
        folder: None,
        command: Some(command.into()),
        unclear: false,
    };
    let gradle = [program(
        r"C:\jdk\bin\java.exe",
        r"java -cp C:\x\gradle-launcher.jar org.gradle.launcher.daemon.bootstrap.GradleDaemon 9.9.4",
    )];
    let mine = [program(
        r"C:\jdk\bin\java.exe",
        r"java -cp C:/Users/Sam/.gradle/wrapper/dists/x.jar org.gradle.launcher.GradleDaemon",
    )];
    let elsewhere = [program(
        r"C:\jdk\bin\java.exe",
        r"java -cp D:\ci\.gradle\wrapper\dists\x.jar org.gradle.launcher.GradleDaemon",
    )];
    let go = [program(r"C:\go\bin\go.exe", "go build ./...")];
    let other = [program(r"C:\jdk\bin\java.exe", "java -jar game.jar")];
    let cache = Path::new(r"C:\Users\sam\.gradle\caches");
    let busy = |kind, programs: &[win::Program]| busy::tool(kind, cache, programs).is_some();
    assert!(busy(Kind::GradleCache, &gradle) && !busy(Kind::GradleCache, &other));
    assert!(busy(Kind::GradleCache, &mine) && !busy(Kind::GradleCache, &elsewhere));
    assert!(busy(Kind::GoBuild, &go) && busy(Kind::GoModules, &go));
    let editor = [program(r"C:\Users\sam\go\bin\gopls.exe", "gopls")];
    let dotnet = [program(r"C:\Program Files\dotnet\dotnet.exe", "dotnet run")];
    assert!(busy(Kind::GoModules, &editor) && busy(Kind::Nuget, &dotnet));
    assert!(!busy(Kind::GoBuild, &gradle) && !busy(Kind::Npm, &go));
}

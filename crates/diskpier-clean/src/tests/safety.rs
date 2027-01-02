//! Ways in which a person could lose work. Each test builds a real project or cache,
//! makes it look three days old, and keeps the normal ten quiet minutes.

use std::{fs::FileTimes, os::windows::fs::FileTimesExt, time::SystemTime};

use super::*;

const LOCK: &str = r#"{"lockfileVersion":3,"packages":{"":{"name":"site"},
    "node_modules/left":{"version":"1.0.0"}}}"#;
const LOCK_WITH_NOTES: &str = r#"{"lockfileVersion":3,"packages":{"":{"name":"site"},
    "node_modules/left":{"version":"1.0.0"},
    "node_modules/notes":{"version":"1.0.0"}}}"#;

/// Makes everything look as if nobody touched it for three days.
pub fn age(top: &Path) {
    let then = SystemTime::now() - Duration::from_secs(3 * 86_400);
    let times = FileTimes::new().set_modified(then).set_created(then);
    let mut all = vec![top.to_owned()];
    while let Some(path) = all.pop() {
        let meta = fs::symlink_metadata(verbatim(&path)).unwrap();
        if meta.is_dir() && !meta.is_symlink() {
            for e in fs::read_dir(verbatim(&path)).unwrap() {
                all.push(path.join(e.unwrap().file_name()));
            }
        }
        let locked = meta.permissions().readonly() && !meta.is_dir();
        let set = |on: bool| {
            let mut p = meta.permissions();
            p.set_readonly(on);
            fs::set_permissions(verbatim(&path), p).unwrap();
        };
        if locked {
            set(false);
        }
        let file = OpenOptions::new()
            .access_mode(0x0100) // Only the dates and attributes.
            .custom_flags(0x0200_0000 | 0x0020_0000) // Folders, and links themselves.
            .open(verbatim(&path))
            .unwrap();
        file.set_times(times).unwrap();
        drop(file);
        if locked {
            set(true);
        }
    }
}

fn package(name: &str) -> String {
    format!(r#"{{"name":"{name}","version":"1.0.0"}}"#)
}

/// A website in Git with `left` installed, and a folder of notes among the packages.
fn site_with_notes() -> (Home, PathBuf) {
    let h = Home::new();
    h.put(r"me\Codex\a\package.json", package("site"));
    h.put(r"me\Codex\a\package-lock.json", LOCK);
    h.put(r"me\Codex\a\.gitignore", "node_modules\n.next\n");
    h.git(&["init", "-q"]);
    h.git(&["add", "-A"]);
    h.git(&["commit", "-qm", "one"]);
    h.put(
        r"me\Codex\a\node_modules\left\package.json",
        package("left"),
    );
    h.put(r"me\Codex\a\node_modules\left\index.js", vec![7u8; BIG]);
    h.put(r"me\Codex\a\node_modules\notes\ideas.md", "my ideas");
    age(&h.at("node_modules"));
    let packages = h.at("node_modules");
    (h, packages)
}

fn kept(seen: &Preview) -> Vec<PathBuf> {
    seen.item.kept.iter().map(|k| k.path.clone()).collect()
}

#[test]
fn preview_kept_folder_survives_metadata_changes() {
    for (file, text) in [
        ("package-lock.json", LOCK_WITH_NOTES),
        ("package-lock.json", "{ damaged"),
        ("yarn.lock", "notes@^1.0.0:\n  version \"1.0.0\"\n"),
        ("pnpm-lock.yaml", "packages:\n\n  notes@1.0.0:\n"),
        (
            "package-lock.json",
            r#"{"dependencies":{"notes":{"version":"1.0.0"}}}"#,
        ),
    ] {
        // Once as plain notes, and once as what could pass for the package itself.
        for disguised in [false, true] {
            let (h, packages) = site_with_notes();
            let ideas = packages.join(r"notes\ideas.md");
            if disguised {
                h.put(
                    r"me\Codex\a\node_modules\notes\package.json",
                    package("notes"),
                );
                age(&packages);
            }
            let seen = h.look(&packages).unwrap();
            assert_eq!(kept(&seen), [packages.join("notes")]);
            h.put(&format!(r"me\Codex\a\{file}"), text);
            let done = h.clear_looked(&seen);
            assert_eq!(
                fs::read_to_string(&ideas).ok().as_deref(),
                Some("my ideas"),
                "{file} {text} {disguised}: {done:?}"
            );
        }
    }
}

type Files = [(&'static str, &'static str)];

/// A project in Git with work that was never committed.
fn repository(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("work.txt"), vec![b'w'; BIG]).unwrap();
    let git = |args: &[&str]| {
        run(Command::new("git").arg("-C").arg(path).args(args));
    };
    git(&["init", "-q"]);
    git(&["add", "work.txt"]);
}

#[test]
fn nested_git_repository_survives_cache_cleanup() {
    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";
    let web = r#"{"source": "https://api.nuget.org/v3/index.json"}"#;
    // The cache, what tells that it's one, something that can go, and where a person
    // could have started a project.
    let caches: [(&str, &Files, String, &[&str]); 8] = [
        (
            r"AppData\Local\npm-cache",
            &[],
            format!(r"_cacache\content-v2\sha512\0a\1b\{HASH}"),
            &[
                r"_cacache\experiments",
                r"_cacache\content-v2\sha512\0a\ab",
                r"_logs\x",
            ],
        ),
        (
            r"AppData\Local\pip\cache",
            &[],
            format!(r"http-v2\0\a\1\b\2\{HASH}"),
            &[r"http-v2\experiments", r"wheels\0a\1b"],
        ),
        (
            r"AppData\Local\uv\cache",
            &[("CACHEDIR.TAG", "x")],
            r"archive-v0\abc\left.py".into(),
            &[
                r"archive-v0\abc\experiments",
                r"archive-v0\mine",
                r"wheels-v5\x",
            ],
        ),
        (
            r".cargo\registry",
            &[
                (
                    r"src\index.crates.io-0123456789abcdef\left-1.0.0\.cargo-ok",
                    "",
                ),
                (r"index\index.crates.io-0123456789abcdef\config.json", ""),
            ],
            r"cache\index.crates.io-0123456789abcdef\left-1.0.0.crate".into(),
            &[
                r"cache\experiments",
                r"src\index.crates.io-0123456789abcdef\experiments",
                r"src\index.crates.io-0123456789abcdef\left-1.0.0\experiments",
                r"index\experiments",
            ],
        ),
        (
            r".gradle\caches",
            &[("CACHEDIR.TAG", "# created by Gradle.")],
            format!(r"modules-2\files-2.1\org\left\1.0\{HASH}\left.jar"),
            &[r"9.9.4\experiments", r"modules-2\files-2.1\experiments"],
        ),
        (
            r".nuget\packages",
            &[(r"left\1.0.0\.nupkg.metadata", web)],
            r"left\1.0.0\left.dll".into(),
            &[r"left\1.0.0\experiments"],
        ),
        (
            r"AppData\Local\go-build",
            &[(
                "README",
                "This directory holds cached build artifacts from the Go build system.",
            )],
            format!(r"0a\0a{HASH}-d"),
            &[r"0a\0b", r"0a\experiments"],
        ),
        (
            r"go\pkg\mod",
            &[],
            r"cache\download\example.com\left\@v\v1.0.0.zip".into(),
            &[
                r"cache\experiments",
                r"example.com\experiments",
                r"example.com\left@v1.0.0\experiments",
            ],
        ),
    ];
    let mut lost = Vec::new();
    for (cache, proof, goes, places) in caches {
        for place in places {
            let h = Home::new();
            let top = h.0.join("me").join(cache);
            for (f, text) in proof {
                h.put(&format!(r"me\{cache}\{f}"), text);
            }
            h.put(&format!(r"me\{cache}\{goes}"), vec![7u8; BIG]);
            let work = top.join(place);
            repository(&work);
            age(&top);
            let status = || {
                // Without that, Git writes what it finds out into the project.
                let args = ["--no-optional-locks", "status", "-s"];
                run(Command::new("git").arg("-C").arg(&work).args(args))
            };
            assert!(status().contains("A  work.txt"));
            let seen = h
                .look(&top)
                .unwrap_or_else(|e| panic!("{cache} {place}: {e}"));
            let done = h.clear_looked(&seen);
            let safe = fs::read(work.join("work.txt")).is_ok_and(|d| d == vec![b'w'; BIG])
                && work.join(".git").join("index").exists();
            if !safe {
                lost.push(format!(r"{cache}\{place}"));
                continue;
            }
            assert!(status().contains("A  work.txt"), "{cache} {place}");
            assert!(
                kept(&seen).iter().any(|k| work.starts_with(k)),
                "{cache} {place}"
            );
            // The rest of the cache still goes.
            done.unwrap_or_else(|e| panic!("{cache} {place}: {e}"));
            assert!(!top.join(&goes).exists(), "{cache} {place}");
        }
    }
    assert!(lost.is_empty(), "lost {lost:#?}");
}

#[test]
fn personal_web_cache_files_survive() {
    let yours = [
        r".next\cache\notes.md",
        r".next\TODO",
        r".next\cache\IDEAS",
        r".next\server\design\logo.psd",
        r".next\static\sketch.png",
        r".next\cache\results.csv",
        r".next\cache\my bundle.js",
        r".next\experiments\a.js",
    ];
    let h = Home::site().0;
    h.put(r"me\Codex\a\.next\cache\bundle.js", vec![7u8; BIG]);
    h.put(r"me\Codex\a\.next\BUILD_ID", "x");
    for f in yours {
        h.put(&format!(r"me\Codex\a\{f}"), "mine");
    }
    let next = h.at(".next");
    age(&next);
    let seen = h.look(&next).unwrap();
    h.clear_looked(&seen).unwrap();
    let lost: Vec<_> = yours.iter().filter(|f| !h.at(f).exists()).collect();
    assert!(lost.is_empty(), "lost {lost:?}");
    for f in yours {
        let told = kept(&seen).iter().any(|k| h.at(f).starts_with(k));
        assert!(told, "{f} isn't in the list");
    }
    assert!(!next.join(r"cache\bundle.js").exists() && !next.join("BUILD_ID").exists());
}

#[test]
fn nested_cargo_documentation_screenshot_survives() {
    let (h, target) = Home::project();
    let yours = [
        r"doc\design\screenshot.png",
        r"doc\demo\img\plan.svg",
        r"doc\notes\todo.md",
        r"screenshots\one.png",
        r"debug\incremental\drafts\a.md",
        r"debug\.fingerprint\me\a.txt",
        r"debug\build\mine\a.txt",
        r"package\mine\a.txt",
    ];
    for f in yours {
        h.put(&format!(r"me\Codex\a\target\{f}"), "my picture");
    }
    h.put(r"me\Codex\a\target\doc\demo\index.html", "made by cargo");
    age(&target);
    let seen = h.look(&target).unwrap();
    h.clear_looked(&seen).unwrap();
    let lost: Vec<_> = yours.iter().filter(|f| !target.join(f).exists()).collect();
    assert!(lost.is_empty(), "lost {lost:?}");
    for f in yours {
        let told = kept(&seen).iter().any(|k| target.join(f).starts_with(k));
        assert!(told, "{f} isn't in the list");
    }
    assert!(!target.join(r"doc\demo\index.html").exists());
}

/// Whatever happens to the lock file while a clearing is stopped halfway.
#[test]
fn an_interrupted_clearing_keeps_what_the_preview_promised() {
    for (when, undo) in [
        (Step::Moved, false),
        (Step::Returning, false),
        (Step::Returned, false),
        (Step::Deleting, false),
        (Step::Moved, true),
        (Step::Returning, true),
    ] {
        let (h, packages) = site_with_notes();
        let before = tree(&packages);
        h.crash(&packages, when, 1);
        h.put(r"me\Codex\a\package-lock.json", LOCK_WITH_NOTES);
        if undo {
            h.settle(|s, job| s.put_back(&job)).unwrap();
            assert_eq!(tree(&packages), before, "{when:?}");
        } else {
            h.settle(|s, job| s.finish(job)).unwrap();
            let left = tree(&packages);
            assert!(
                left.keys().eq(["notes", r"notes\ideas.md"]),
                "{when:?}: {left:?}"
            );
        }
        h.store_is_empty();
    }
}

#[test]
fn only_what_was_agreed_to_can_be_finished() {
    let (h, packages) = site_with_notes();
    h.crash(&packages, Step::Moved, 1);
    let late = h.held().join(r"left\late.txt");
    fs::write(&late, "just saved").unwrap();
    assert!(h.settle(|s, job| s.finish(job)).is_err());
    assert!(late.exists());
    // Notes from before this check don't say what may go, so they can only be undone.
    fs::remove_file(&late).unwrap();
    let id = h.held().file_name().unwrap().to_owned();
    let note = h.0.join("store").join(id).with_extension("note");
    let text = fs::read_to_string(&note).unwrap();
    let mut old: Vec<&str> = text.lines().collect();
    assert_eq!(old.remove(0), "diskpier 3");
    old.remove(4);
    let old = format!("diskpier 2\n{}\n", old.join("\n"));
    fs::write(&note, &old).unwrap();
    assert!(h.settle(|s, job| s.finish(job)).is_err());
    fs::write(&note, old.replace("moving", "deleting")).unwrap();
    assert!(h.settle(|s, job| s.put_back(&job)).is_err());
    fs::write(&note, old).unwrap();
    h.settle(|s, job| s.put_back(&job)).unwrap();
    assert!(packages.join(r"left\index.js").exists());
    h.store_is_empty();
}

/// Some people fix a package where it lies, or keep a note beside what it explains.
#[test]
fn what_someone_changed_in_a_package_stays() {
    let (h, packages) = site_with_notes();
    let yours = [r"left\patched.js", r"left\why.md"];
    for f in yours {
        h.put(&format!(r"me\Codex\a\node_modules\{f}"), "my fix");
    }
    age(&packages);
    // A day after the package was unpacked.
    let later = SystemTime::now() - Duration::from_secs(2 * 86_400);
    for (f, times) in [
        (yours[0], FileTimes::new().set_modified(later)),
        (yours[1], FileTimes::new().set_created(later)),
    ] {
        let file = OpenOptions::new().write(true).open(packages.join(f));
        file.unwrap().set_times(times).unwrap();
    }
    let seen = h.look(&packages).unwrap();
    h.clear_looked(&seen).unwrap();
    for f in yours {
        assert_eq!(fs::read(packages.join(f)).unwrap(), b"my fix", "{f}");
        assert!(kept(&seen).contains(&packages.join(f)), "{f}");
    }
    assert!(!packages.join(r"left\index.js").exists());
}

/// npm's download cache with two sections of the same size.
/// Moving keeps both dates, so the file looks older than the folder it is in now.
#[test]
fn old_files_moved_into_an_unpacked_folder_stay() {
    let (h, packages) = site_with_notes();
    h.put(r"me\Codex\a\thesis.md", "my thesis");
    h.put(r"me\Codex\a\drafts\one.docx", "my chapter");
    let then = SystemTime::now() - Duration::from_secs(30 * 86_400);
    let times = FileTimes::new().set_modified(then).set_created(then);
    for p in ["thesis.md", r"drafts\one.docx", "drafts"] {
        let file = OpenOptions::new()
            .access_mode(0x0100)
            .custom_flags(0x0200_0000)
            .open(h.at(p));
        file.unwrap().set_times(times).unwrap();
    }
    let left = packages.join("left");
    fs::rename(h.at("thesis.md"), left.join("thesis.md")).unwrap();
    fs::rename(h.at("drafts"), left.join("drafts")).unwrap();
    // It was moved in a day ago, which is two days after the installation.
    let day = SystemTime::now() - Duration::from_secs(86_400);
    let file = OpenOptions::new()
        .access_mode(0x0100)
        .custom_flags(0x0200_0000)
        .open(&left);
    let times = FileTimes::new().set_modified(day);
    file.unwrap().set_times(times).unwrap();

    let seen = h.look(&packages).unwrap();
    assert!(kept(&seen).contains(&left.join("thesis.md")));
    assert!(kept(&seen).contains(&left.join("drafts")));
    h.clear_looked(&seen).unwrap();
    assert_eq!(fs::read(left.join("thesis.md")).unwrap(), b"my thesis");
    let chapter = fs::read(left.join(r"drafts\one.docx"));
    assert_eq!(chapter.unwrap(), b"my chapter");
    assert!(!left.join("index.js").exists());
}

/// pnpm and uv link files from their store, which are older than the package's folder.
#[test]
fn older_files_that_came_with_a_package_go() {
    let (h, packages) = site_with_notes();
    h.put(r"me\store\old.js", vec![7u8; BIG]);
    age(&h.0.join(r"me\store"));
    let then = SystemTime::now() - Duration::from_secs(40 * 86_400);
    let old = OpenOptions::new()
        .write(true)
        .open(h.0.join(r"me\store\old.js"))
        .unwrap();
    old.set_times(FileTimes::new().set_modified(then).set_created(then))
        .unwrap();
    drop(old);
    let linked = packages.join(r"left\old.js");
    fs::hard_link(h.0.join(r"me\store\old.js"), &linked).unwrap();
    // Python writes a folder of its own there when it runs, so the date is a later one.
    let times = SystemTime::now() - Duration::from_secs(86_400);
    let left = OpenOptions::new()
        .access_mode(0x0100)
        .custom_flags(0x0200_0000)
        .open(packages.join("left"));
    let times = FileTimes::new().set_modified(times);
    left.unwrap().set_times(times).unwrap();
    let seen = h.look(&packages).unwrap();
    assert_eq!(kept(&seen), [packages.join("notes")]);
    h.clear_looked(&seen).unwrap();
    assert!(!linked.exists() && h.0.join(r"me\store\old.js").exists());
}

#[test]
fn libraries_copied_beside_a_built_program_stay() {
    let (h, target) = Home::project();
    h.put(r"me\Codex\a\target\debug\SDL2.dll", "the only copy");
    h.put(r"me\Codex\a\target\debug\licensed.lib", "bought");
    h.put(
        r"me\Codex\a\target\debug\deps\my_app-0123456789abcdef.exe",
        vec![7u8; BIG],
    );
    // Cargo gives it a second name, and a copy where the drive can't do that.
    let deps = target.join(r"debug\deps\my_app-0123456789abcdef.exe");
    fs::hard_link(&deps, target.join(r"debug\my-app.exe")).unwrap();
    h.put(r"me\Codex\a\target\debug\tool.exe", vec![7u8; BIG]);
    h.put(r"me\Codex\a\target\debug\tool.d", "tool.exe: main.rs");
    age(&target);
    let seen = h.look(&target).unwrap();
    let mine = ["SDL2.dll", "licensed.lib"].map(|n| target.join("debug").join(n));
    for m in &mine {
        assert!(kept(&seen).contains(m), "{m:?} isn't in {:?}", kept(&seen));
    }
    h.clear_looked(&seen).unwrap();
    assert!(mine.iter().all(|m| m.exists()));
    for gone in [
        "my-app.exe",
        "tool.exe",
        "tool.d",
        r"deps\my_app-0123456789abcdef.exe",
    ] {
        assert!(!target.join("debug").join(gone).exists(), "{gone}");
    }
}

#[test]
fn notes_among_the_checksums_of_go_stay() {
    let h = Home::new();
    let sums = r"go\pkg\mod\cache\download\sumdb\sum.golang.org";
    let go = [
        r"lookup\example.com\left@v0.0.0-20250102030405-abcdef012345",
        r"tile\8\0\x001\234",
        r"tile\8\1\004.p\17",
    ];
    let mine = [r"tile\8\0\notes", r"lookup\why.md"];
    for f in go.iter().chain(&mine) {
        h.put(&format!(r"me\{sums}\{f}"), "x");
    }
    h.put(r"me\go\pkg\mod\cache\download\big.zip", vec![7u8; BIG]);
    let top = h.0.join(r"me\go\pkg\mod");
    age(&top);
    let seen = h.look(&top).unwrap();
    h.clear_looked(&seen).unwrap();
    let sums = h.0.join("me").join(sums);
    assert!(
        go.iter().all(|f| !sums.join(f).exists()),
        "{:?}",
        kept(&seen)
    );
    assert!(
        mine.iter().all(|f| sums.join(f).exists()),
        "{:?}",
        kept(&seen)
    );
}

#[test]
fn the_connection_of_turborepo_stays() {
    let (h, _) = site_with_notes();
    h.put(r"me\Codex\a\.gitignore", "node_modules\n.turbo\n");
    h.put(r"me\Codex\a\.turbo\config.json", r#"{"teamId":"mine"}"#);
    h.put(
        r"me\Codex\a\.turbo\cache\0123456789abcdef.tar.zst",
        vec![7u8; BIG],
    );
    let turbo = h.at(".turbo");
    age(&turbo);
    let seen = h.look(&turbo).unwrap();
    assert_eq!(kept(&seen), [turbo.join("config.json")]);
    h.clear_looked(&seen).unwrap();
    assert!(turbo.join("config.json").exists() && !turbo.join("cache").exists());
}

/// A build writes a file between the check and the move, so that one comes back.
#[test]
fn only_what_was_really_deleted_is_counted() {
    let (h, target) = Home::project();
    age(&target);
    let seen = h.look(&target).unwrap();
    let big = target.join(r"debug\deps\a.rlib");
    let ask = Ask {
        quiet: QUIET,
        ..ALONE
    };
    let mut hook = |s| {
        if s == Step::Noted {
            fs::write(&big, vec![9u8; BIG])?;
        }
        Ok(())
    };
    let done = h.run(&seen, ask, &mut hook).unwrap();
    assert!(big.exists());
    assert!(done.bytes <= seen.item.bytes - BIG as u64, "{}", done.bytes);
    assert_eq!(h.history()[0].bytes, done.bytes);
}

/// Less than agreed is still agreed.
#[test]
fn what_lost_a_file_before_a_crash_can_be_finished() {
    let (h, target) = Home::project();
    age(&target);
    let seen = h.look(&target).unwrap();
    let ask = Ask {
        quiet: QUIET,
        ..ALONE
    };
    let die = panic::AssertUnwindSafe(|| {
        let mut hook = |s| {
            if s == Step::Noted {
                fs::remove_file(target.join(r"release\deps\c.d"))?;
            }
            if s == Step::Returned {
                panic::resume_unwind(Box::new("power cut"));
            }
            Ok(())
        };
        h.run(&seen, ask, &mut hook)
    });
    assert!(panic::catch_unwind(die).is_err());
    let job = h.job();
    assert!(!job.deleting);
    h.store().finish(job).unwrap();
}

fn npm_cache() -> (Home, PathBuf, [&'static str; 2]) {
    let h = Home::new();
    let cache = h.0.join(r"me\AppData\Local\npm-cache");
    let files = [
        r"_cacache\content-v2\sha512\0a\1b\0123456789abcdef",
        r"_logs\2026-01-01T00_00_00_000Z-debug-0.log",
    ];
    for f in files {
        h.put(&format!(r"me\AppData\Local\npm-cache\{f}"), vec![7u8; BIG]);
    }
    (h, cache, files)
}

#[test]
fn partial_cache_cleanup_is_reported_accurately() {
    let big = BIG as u64;
    let hold = |path: &Path| {
        let mut open = OpenOptions::new();
        open.read(true).share_mode(1).open(path).unwrap()
    };
    // A file held open in the second section.
    let (h, cache, files) = npm_cache();
    let open = hold(&cache.join(files[1]));
    let done = h.clear(&cache).unwrap();
    assert!(matches!(done.problem, Some(Skip::Open)), "{done:?}");
    let sections: Vec<_> = (done.sections.iter())
        .map(|s| {
            (
                s.path.strip_prefix(&cache).unwrap().to_str().unwrap(),
                s.progress,
                s.bytes,
            )
        })
        .collect();
    assert_eq!(
        sections,
        [
            ("_cacache", Progress::Cleared, big),
            ("_logs", Progress::Stopped, big)
        ]
    );
    assert_eq!((done.bytes, done.size), (big, big));
    let history = || {
        h.history()
            .iter()
            .map(|e| (e.bytes, e.places))
            .collect::<Vec<_>>()
    };
    assert_eq!(history(), [(big, 1)]);
    assert!(!cache.join("_cacache").exists() && cache.join(files[1]).exists());
    h.store_is_empty();
    drop(open);
    // The rest goes the next time, after npm was used again. That is a second entry.
    thread::sleep(Duration::from_millis(1100));
    h.put(
        &format!(r"me\AppData\Local\npm-cache\{}", files[0]),
        "small",
    );
    h.clear(&cache).unwrap();
    let again = history();
    assert!(again.len() == 2 && again[1] == (big, 1), "{again:?}");
    assert!((big..big + 8192).contains(&again[0].0), "{again:?}");

    // A file held open in the first one: then nothing was cleared, and that is an error.
    let (h, cache, files) = npm_cache();
    let open = hold(&cache.join(files[0]));
    let before = tree(&cache);
    assert!(matches!(h.clear(&cache), Err(Skip::Open)));
    assert_eq!(tree(&cache), before);
    assert_eq!(h.history(), []);
    drop(open);

    // Trouble at every step of either section.
    let steps = [Step::Noted, Step::Moved, Step::Returned, Step::Deleting];
    for (step, section) in steps.iter().flat_map(|s| [(*s, 1), (*s, 2)]) {
        let (h, cache, files) = npm_cache();
        let mut left = section;
        let done = h.meddle(&cache, step, || {
            left -= 1;
            match left {
                0 => Err(io::Error::other("disk trouble")),
                _ => Ok(()),
            }
        });
        let about = format!("{step:?} {section}: {done:?}");
        let started = step == Step::Deleting;
        let problem = match (section, done) {
            (1, done) => done.unwrap_err(),
            (_, done) => {
                let done = done.unwrap();
                assert_eq!(done.bytes, big, "{about}");
                let progress: Vec<_> = done.sections.iter().map(|s| s.progress).collect();
                assert_eq!(progress, [Progress::Cleared, Progress::Stopped], "{about}");
                assert!(!cache.join(files[0]).exists(), "{about}");
                done.problem.unwrap()
            }
        };
        assert_eq!(matches!(problem, Skip::Unfinished(_)), started, "{about}");
        // The section is where it was, or can be finished after a restart.
        assert_ne!(cache.join(files[section - 1]).exists(), started, "{about}");
        let jobs = h.store().leftovers().unwrap().jobs;
        assert_eq!(jobs.len(), usize::from(started), "{about}");
        for job in jobs {
            h.store().finish(job).unwrap();
        }
        h.store_is_empty();
        // What was finished later is part of the same clearing, so nothing counts twice.
        let cleared = section - 1 + usize::from(started);
        let want = [(cleared as u64 * big, 1)];
        let history: Vec<_> = h.history().iter().map(|e| (e.bytes, e.places)).collect();
        assert_eq!(history, want[..cleared.min(1)], "{about}");
    }
}

#[test]
fn the_history_survives_a_crash_and_a_file_that_cannot_be_written() {
    let (h, packages) = site_with_notes();
    let log = h.0.join("store").join(LOG);
    // Nothing can be added, but what was asked for still gets done.
    fs::create_dir_all(&log).unwrap();
    let done = h.clear(&packages).unwrap();
    assert!(done.problem.is_none() && done.bytes >= BIG as u64);
    let notes = || {
        let all = tree(&h.0.join("store"));
        all.keys().filter(|k| k.ends_with(".note")).count()
    };
    assert_eq!(notes(), 1);
    assert!(h.store().leftovers().unwrap().jobs.is_empty());
    assert_eq!(notes(), 1, "it was forgotten");
    // The next start adds it, once.
    fs::remove_dir(&log).unwrap();
    for _ in 0..2 {
        assert!(h.store().leftovers().unwrap().jobs.is_empty());
        let history = h.history();
        assert_eq!((history.len(), history[0].bytes), (1, done.bytes));
    }
    h.store_is_empty();

    // A power cut once deleting has begun.
    let (h, packages) = site_with_notes();
    h.crash(&packages, Step::Deleting, 1);
    assert_eq!(h.history(), []);
    let held = h.held();
    fs::remove_dir_all(&held).unwrap();
    assert!(h.store().leftovers().unwrap().jobs.is_empty());
    assert_eq!(h.history().len(), 1);
    assert_eq!(h.history()[0].bytes, done.bytes);
    h.store_is_empty();

    // Put back again, it was never cleared.
    let (h, packages) = site_with_notes();
    h.crash(&packages, Step::Returned, 1);
    h.settle(|s, job| s.put_back(&job)).unwrap();
    assert_eq!(h.history(), []);
}

/// pnpm and others give one file several names, in folders that are cleared apart.
#[test]
fn a_file_in_two_sections_comes_back_with_the_second() {
    let (h, cache, files) = npm_cache();
    let big = BIG as u64;
    let shared = cache.join(r"_cacache\content-v2\sha512\0a\1b\fedcba9876543210");
    fs::hard_link(cache.join(files[1]), &shared).unwrap();
    let seen = h.see(&cache).unwrap();
    assert_eq!(
        (seen.item.bytes, seen.shared, seen.size),
        (2 * big, 0, 2 * big)
    );
    let done = h.clear_seen(&seen).unwrap();
    assert_eq!((done.bytes, done.size), (2 * big, 2 * big));
    let sections: Vec<u64> = done.sections.iter().map(|s| s.bytes).collect();
    assert_eq!(sections, [big, big]);
    assert_eq!(h.history()[0].bytes, 2 * big);
}

#[test]
fn mixed_hard_links_are_accounted_for() {
    const LINKED: usize = 2_093_056;
    let big = BIG as u64;
    let (h, packages) = Home::site();
    let small: u64 = fs::metadata(packages.join(r"left\package.json"))
        .unwrap()
        .len();
    let near = |got: u64, want: u64| assert!((want..want + 8192).contains(&got), "{got} {want}");
    // The biggest file is ordinary, and the next one is shared with another folder.
    h.put(r"store\blob", vec![7u8; LINKED]);
    fs::hard_link(h.0.join(r"store\blob"), packages.join(r"left\blob.js")).unwrap();
    let seen = h.see(&packages).unwrap();
    near(seen.item.bytes, big);
    assert_eq!(seen.shared, LINKED as u64);
    assert_eq!(seen.size, big + LINKED as u64 + small);

    // Two names in one folder are one file, and it does come back.
    h.put(r"me\Codex\a\node_modules\left\one.js", vec![7u8; BIG]);
    fs::hard_link(packages.join(r"left\one.js"), packages.join(r"left\two.js")).unwrap();
    let seen = h.see(&packages).unwrap();
    near(seen.item.bytes, 2 * big);
    assert_eq!(seen.shared, LINKED as u64);

    // A file shared by two folders comes back only if both are cleared.
    let next = h.at(".next");
    h.put(r"me\Codex\a\.next\cache\own.js", vec![7u8; BIG]);
    fs::hard_link(
        packages.join(r"left\index.js"),
        next.join(r"cache\index.js"),
    )
    .unwrap();
    let both = [h.see(&packages).unwrap(), h.see(&next).unwrap()];
    near(both[0].item.bytes, big);
    near(both[1].item.bytes, big);
    let (back, shared) = together(&both);
    near(back, 3 * big);
    assert_eq!(shared, LINKED as u64);
    // Clearing them one by one gives the same, whatever was known before the first.
    let done = both.map(|seen| h.clear_seen(&seen).unwrap());
    near(done[0].bytes, big);
    near(done[1].bytes, 2 * big);
    assert!(h.0.join(r"store\blob").exists());

    // Windows can store a file in less space than its size.
    let (h, packages) = Home::site();
    h.put(r"me\Codex\a\node_modules\left\even.js", vec![7u8; 4 * BIG]);
    let even = packages.join(r"left\even.js");
    run(Command::new("compact").arg("/c").arg(even));
    let seen = h.see(&packages).unwrap();
    assert!(seen.item.bytes < 2 * big, "{}", seen.item.bytes);
    assert_eq!(seen.size, 5 * big + small);
    // What came back is counted from the files again, not copied from the preview.
    h.put(r"store\even", "");
    fs::remove_file(h.0.join(r"store\even")).unwrap();
    fs::hard_link(packages.join(r"left\index.js"), h.0.join(r"store\even")).unwrap();
    let done = h.clear_seen(&seen).unwrap();
    assert_eq!(done.size, 5 * big + small);
    assert_eq!(done.bytes, seen.item.bytes - big);
}

/// Files that are mostly holes, such as the disk of a virtual machine.
#[test]
fn a_sparse_file_counts_only_what_it_takes() {
    let (h, packages) = Home::site();
    let path = packages.join(r"left\holes.js");
    fs::write(&path, "x").unwrap();
    run(Command::new("fsutil")
        .args(["sparse", "setflag"])
        .arg(&path));
    let file = OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(64 << 20).unwrap();
    drop(file);
    let seen = h.see(&packages).unwrap();
    assert!(seen.item.bytes < 2 * BIG as u64, "{}", seen.item.bytes);
    assert!(seen.size > 64 << 20);
}

#[test]
fn nothing_is_cleared_with_too_many_rights_or_unknown_ones() {
    let h = Home::new();
    for rights in [Rights::Administrator, Rights::Unknown] {
        for practice in [true, false] {
            let folder = h.0.join("store");
            let e = Store::open(folder.clone(), practice, rights).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            assert!(!folder.exists(), "it made a folder");
        }
    }
    // Whenever Windows gives no answer, that counts as too many.
    assert_eq!(win::rights_of(std::ptr::null_mut()), Rights::Unknown);
    assert!(Rights::Unknown.refusal().is_some() && Rights::Normal.refusal().is_none());
    // These can't both be right, and the tests run in either way.
    let app = Store::new(h.0.join("app"));
    assert_eq!(app.is_ok(), rights() == Rights::Normal);
}

#[test]
fn practice_never_sees_what_the_app_left_behind() {
    let (h, target) = Home::project();
    h.crash(&target, Step::Moved, 1);
    if rights() == Rights::Normal {
        let mut practice = Store::practice(h.0.join("store")).unwrap();
        let left = practice.leftovers().unwrap();
        assert!(left.jobs.is_empty() && left.lost.is_empty());
    }
    // A practice store also refuses to settle a clearing outside a practice folder.
    fs::remove_file(h.0.join(PRACTICE)).unwrap();
    let held = tree(&h.held());
    assert!(h.settle(|s, job| s.put_back(&job)).is_err());
    assert!(h.settle(|s, job| s.finish(job)).is_err());
    assert_eq!(tree(&h.held()), held);
}

/// The number of folders that are read says more than a stopwatch on a busy PC. The
/// benchmark has the times.
#[test]
fn preview_scaling_with_unrelated_projects() {
    let (h, packages) = site_with_notes();
    let read = || {
        let control = Control::default();
        let ask = Ask {
            quiet: QUIET,
            ..ALONE
        };
        let places = h.places();
        let seen = Session::with(&places, &control, ask)
            .preview(&packages)
            .unwrap();
        (control.progress(), seen.item.bytes, kept(&seen))
    };
    let alone = read();
    for n in 0..10 {
        h.put(&format!(r"me\Codex\a\sites\{n}\package.json"), "{}");
        h.put(
            &format!(r"me\Codex\a\sites\{n}\.next\cache\a.js"),
            vec![7u8; BIG],
        );
        h.put(&format!(r"me\Codex\a\{n}\package.json"), "{}");
    }
    assert_eq!(read(), alone);
}

#[test]
fn a_preview_can_be_stopped() {
    let (h, packages) = site_with_notes();
    let (places, control) = (h.places(), Control::default());
    control.stop();
    let seen = Session::with(&places, &control, ALONE).preview(&packages);
    assert!(matches!(seen, Err(Skip::Stopped)), "{seen:?}");
}

/// Both kinds of program keep their folder in another place.
#[test]
fn the_folder_and_command_of_a_program_are_found() {
    let h = Home::new();
    let windows = PathBuf::from(env::var_os("SystemRoot").unwrap());
    for kind in ["System32", "SysWOW64"] {
        let mut child = Command::new(windows.join(kind).join("PING.EXE"))
            .args(["-n", "60", "127.0.0.1"])
            .current_dir(&h.0)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        thread::sleep(Duration::from_millis(300));
        let found = win::folder_and_command(child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        let (folder, command) = found;
        let folder = folder.unwrap_or_else(|| panic!("no folder for {kind}"));
        assert_eq!(folder.components().collect::<PathBuf>(), h.0, "{kind}");
        assert!(command.unwrap().contains("-n 60 127.0.0.1"), "{kind}");
    }
}

/// One that loads files as it goes, when Windows won't say from where.
#[test]
fn a_program_that_cannot_be_seen_is_no_permission() {
    let (h, packages) = site_with_notes();
    let hidden = || {
        Ok(vec![win::Program {
            file: "node.exe".into(),
            folder: None,
            command: None,
            unclear: true,
        }])
    };
    let seen = h.check(
        &packages,
        Ask {
            quiet: NOW,
            programs: hidden,
        },
    );
    assert!(
        matches!(seen, Err(Skip::Busy(Busy::Unclear(_)))),
        "{seen:?}"
    );
    // It can't be told apart from no answer at all.
    let failed = || Err(io::Error::other("no list"));
    let seen = h.check(
        &packages,
        Ask {
            quiet: NOW,
            programs: failed,
        },
    );
    assert!(matches!(seen, Err(Skip::Failed(_))), "{seen:?}");
}

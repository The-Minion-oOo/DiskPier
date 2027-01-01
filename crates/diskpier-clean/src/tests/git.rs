//! Download caches that lie in somebody's Git project, or are one.

use super::{safety::age, *};

const ID: &str = "0123456789abcdef0123456789abcdef01234567";

type Files = Vec<(&'static str, &'static str)>;

/// For each kind of cache: its place, what shows that it's one, and a big file that goes.
fn caches() -> Vec<(&'static str, Files, String)> {
    let cargo = "index.crates.io-0123456789abcdef";
    let web = r#"{"source": "https://api.nuget.org/v3/index.json"}"#;
    let go = "This directory holds cached build artifacts from the Go build system.";
    vec![
        (
            r"AppData\Local\npm-cache",
            vec![],
            format!(r"_cacache\content-v2\sha512\0a\1b\{ID}"),
        ),
        (
            r"AppData\Local\pip\cache",
            vec![],
            format!(r"http-v2\0\a\1\b\2\{ID}"),
        ),
        (
            r"AppData\Local\uv\cache",
            vec![("CACHEDIR.TAG", "x")],
            r"archive-v0\abc\left.py".into(),
        ),
        (
            r".cargo\registry",
            vec![(r"index\index.crates.io-0123456789abcdef\config.json", "")],
            format!(r"cache\{cargo}\left-1.0.0.crate"),
        ),
        (
            r".gradle\caches",
            vec![("CACHEDIR.TAG", "# created by Gradle.")],
            format!(r"modules-2\files-2.1\org\left\1.0\{ID}\left.jar"),
        ),
        (
            r".nuget\packages",
            vec![(r"left\1.0.0\.nupkg.metadata", web)],
            r"left\1.0.0\left.dll".into(),
        ),
        (
            r"AppData\Local\go-build",
            vec![("README", go)],
            format!(r"0a\0a{ID}-d"),
        ),
        (
            r"go\pkg\mod",
            vec![],
            r"cache\download\example.com\left\@v\v1.0.0.zip".into(),
        ),
    ]
}

/// A cache with one big file. Returns both.
fn cache(place: &str, proof: &[(&str, &str)], goes: &str) -> (Home, PathBuf, PathBuf) {
    let h = Home::new();
    let top = h.0.join("me").join(place);
    for (f, text) in proof {
        h.put(&format!(r"me\{place}\{f}"), text);
    }
    h.put(&format!(r"me\{place}\{goes}"), vec![7u8; BIG]);
    let file = top.join(goes);
    (h, top, file)
}

fn git(top: &Path, args: &[&str]) -> String {
    let set = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    run(Command::new("git").args(set).arg("-C").arg(top).args(args))
}

fn refused(seen: Result<Preview, Skip>) -> String {
    match seen {
        Err(Skip::NotRebuildable(why)) => why.join(" "),
        other => panic!("{other:?}"),
    }
}

#[test]
fn caches_without_git_still_go() {
    at_once(&caches(), |(place, proof, goes)| {
        let (h, top, file) = cache(place, proof, goes);
        age(&top);
        let seen = h.look(&top).unwrap_or_else(|e| panic!("{place}: {e}"));
        h.clear_looked(&seen).unwrap();
        assert!(!file.exists(), "{place}");
    });
}

/// Git has the first version, and only the cache has the second one.
#[test]
fn work_in_a_cache_that_git_tracks_survives() {
    at_once(&caches(), |(place, proof, goes)| {
        // The project is the cache itself, the folder above it, or the whole user folder.
        for above in [0, 1, usize::MAX] {
            for staged in [false, true] {
                let about = format!("{place}, {above} above, staged {staged}");
                let (h, top, file) = cache(place, proof, goes);
                let repo = match above {
                    usize::MAX => h.0.join("me"),
                    n => top.ancestors().nth(n).unwrap().to_owned(),
                };
                git(&repo, &["init", "-q"]);
                let name = file.strip_prefix(&repo).unwrap().to_str().unwrap();
                git(&repo, &["add", "-f", name]);
                git(&repo, &["commit", "-qm", "one"]);
                fs::write(&file, vec![8u8; BIG]).unwrap();
                if staged {
                    git(&repo, &["add", "-f", name]);
                }
                age(&h.0.join("me"));
                let why = refused(h.look(&top));
                let word = if above == 0 {
                    "its own history"
                } else {
                    "Git tracks"
                };
                assert!(why.contains(word), "{about}: {why}");
                assert!(fs::read(&file).unwrap() == vec![8u8; BIG], "{about}");
            }
        }
    });
}

/// Exactly what was reported: a log that Git tracks, changed and not staged.
#[test]
fn an_edited_log_in_an_npm_cache_project_survives() {
    let log = r"_logs\2026-01-01T00_00_00_000Z-debug-0.log";
    let (h, top, _) = {
        let goes = r"_cacache\content-v2\sha512\0a\1b\0123456789abcdef";
        cache(r"AppData\Local\npm-cache", &[], goes)
    };
    h.put(
        &format!(r"me\AppData\Local\npm-cache\{log}"),
        vec![7u8; BIG],
    );
    git(&top, &["init", "-q"]);
    git(&top, &["add", "-f", "_logs"]);
    fs::write(top.join(log), vec![8u8; BIG]).unwrap();
    age(&top);
    refused(h.look(&top));
    assert!(fs::read(top.join(log)).unwrap() == vec![8u8; BIG]);
}

/// Many people keep a few settings of their user folder in Git. That says nothing about the
/// caches in it, as long as Git has none of their files.
#[test]
fn a_project_around_a_cache_that_has_nothing_in_it() {
    at_once(&caches(), |(place, proof, goes)| {
        let (h, top, file) = cache(place, proof, goes);
        h.put(r"me\.gitconfig", "[user]");
        h.put(r"me\package.json", "{}");
        let home = h.0.join("me");
        git(&home, &["init", "-q"]);
        git(&home, &["add", ".gitconfig"]);
        age(&top);
        let seen = h.look(&top).unwrap_or_else(|e| panic!("{place}: {e}"));
        // Git gets a file of it before the person says yes. So nothing goes.
        let name = file.strip_prefix(&home).unwrap().to_str().unwrap();
        git(&home, &["add", "-f", name]);
        let done = h.clear_looked(&seen);
        assert!(matches!(done, Err(Skip::NotRebuildable(_))), "{done:?}");
        assert!(fs::read(&file).unwrap() == vec![7u8; BIG], "{place}");
        // Or the cache becomes a project itself.
        git(&home, &["rm", "-q", "--cached", name]);
        git(&top, &["init", "-q"]);
        let done = h.clear_looked(&seen);
        assert!(matches!(done, Err(Skip::NotRebuildable(_))), "{done:?}");
        fs::rename(top.join(".git"), h.0.join("gone")).unwrap();
        age(&top);
        let seen = h.look(&top).unwrap();
        h.clear_looked(&seen).unwrap();
        assert!(!file.exists(), "{place}");
    });
}

/// Nobody can say what is in there, and that isn't the same as nothing.
#[test]
fn a_project_around_a_cache_that_git_cannot_read() {
    let (place, proof, goes) = &caches()[0];
    type Break = fn(&Path);
    let broken: [(&str, Break); 5] = [
        ("HEAD", |home| {
            git(home, &["init", "-q"]);
            fs::write(home.join(r".git\HEAD"), "broken").unwrap();
        }),
        ("index", |home| {
            git(home, &["init", "-q"]);
            fs::write(home.join(r".git\index"), "broken").unwrap();
        }),
        ("an empty file", |home| {
            fs::write(home.join(".git"), "").unwrap()
        }),
        ("a worktree that is gone", |home| {
            fs::write(home.join(".git"), "gitdir: C:/nowhere/at/all").unwrap();
        }),
        ("Mercurial", |home| {
            fs::create_dir(home.join(".hg")).unwrap()
        }),
    ];
    for (what, break_it) in broken {
        let (h, top, file) = cache(place, proof, goes);
        break_it(&h.0.join("me"));
        age(&top);
        refused(h.look(&top));
        assert!(file.exists(), "{what}");
    }
    // A history of any kind right in the cache.
    for name in [".git", ".hg", ".svn", ".jj"] {
        let (h, top, _) = cache(place, proof, goes);
        fs::create_dir(top.join(name)).unwrap();
        age(&top);
        let why = refused(h.look(&top));
        assert!(why.contains("its own history"), "{name}: {why}");
        // The second line of defence, for a folder that got past the label.
        let (parts, stays) = inside::parts(Kind::Npm, &top).unwrap();
        assert!(parts.is_empty() && stays == [top], "{name}");
    }
}

/// One project in another, and only one of them knows the file.
#[test]
fn every_project_around_a_cache_is_asked() {
    at_once(&caches(), |(place, proof, goes)| {
        for knows in ["outer", "nearest", "both", "none"] {
            let about = format!("{place}, {knows}");
            let (h, top, file) = cache(place, proof, goes);
            let (outer, nearest) = (h.0.join("me"), top.parent().unwrap());
            for (repo, is_one) in [(&*outer, "outer"), (nearest, "nearest")] {
                // Git stays out of a project inside another one, so the outer one is first.
                git(repo, &["init", "-q"]);
                if knows == is_one || knows == "both" {
                    let name = file.strip_prefix(repo).unwrap().to_str().unwrap();
                    git(repo, &["add", "-f", name]);
                }
            }
            if knows != "none" {
                fs::write(&file, vec![8u8; BIG]).unwrap();
            }
            age(&h.0.join("me"));
            let seen = h.look(&top);
            if knows == "none" {
                h.clear_looked(&seen.unwrap()).unwrap();
                assert!(!file.exists(), "{about}");
            } else {
                let why = refused(seen);
                assert!(why.contains("Git tracks"), "{about}: {why}");
                assert!(fs::read(&file).unwrap() == vec![8u8; BIG], "{about}");
            }
        }
    });
}

/// Three projects around a cache, and the one in the middle or the outermost has a file.
#[test]
fn a_project_far_up_counts_as_much() {
    let (place, proof, goes) = &caches()[0];
    for knows in [r"me", r"me\AppData"] {
        let (h, top, file) = cache(place, proof, goes);
        for repo in [r"me", r"me\AppData", r"me\AppData\Local"] {
            let repo = &h.0.join(repo);
            git(repo, &["init", "-q"]);
            if *repo == h.0.join(knows) {
                let name = file.strip_prefix(repo).unwrap().to_str().unwrap();
                git(repo, &["add", "-f", name]);
            }
        }
        age(&h.0.join("me"));
        assert!(refused(h.look(&top)).contains("Git tracks"), "{knows}");
        assert!(file.exists(), "{knows}");
    }
}

/// An outer project that appears, or gets a file, after the preview.
#[test]
fn an_outer_project_that_changes_after_the_preview() {
    let (place, proof, goes) = &caches()[0];
    let (h, top, file) = cache(place, proof, goes);
    let (home, local) = (h.0.join("me"), top.parent().unwrap().to_owned());
    let name = file.strip_prefix(&home).unwrap().to_str().unwrap();
    git(&local, &["init", "-q"]);
    age(&top);
    let seen = h.look(&top).unwrap();
    // The nearest project would stop Git from adding it, as it does for a person.
    fs::rename(local.join(".git"), h.0.join("aside")).unwrap();
    git(&home, &["init", "-q"]);
    git(&home, &["add", "-f", name]);
    fs::rename(h.0.join("aside"), local.join(".git")).unwrap();
    let why = refused(h.clear_looked(&seen).map(|_| unreachable!()));
    assert!(why.contains("Git tracks"), "{why}");
    assert!(file.exists());
    // It's gone again, and so is the nearest one.
    for (repo, aside) in [(&home, "one"), (&local, "two")] {
        fs::rename(repo.join(".git"), h.0.join(aside)).unwrap();
    }
    h.clear_looked(&seen).unwrap();
    assert!(!file.exists());
}

/// What one project can't say, the other one doesn't say for it.
#[test]
fn a_damaged_project_among_others() {
    let (place, proof, goes) = &caches()[0];
    for damaged in ["me", r"me\AppData\Local"] {
        for file in ["HEAD", "index"] {
            let (h, top, big) = cache(place, proof, goes);
            for repo in ["me", r"me\AppData\Local"] {
                git(&h.0.join(repo), &["init", "-q"]);
            }
            fs::write(h.0.join(damaged).join(".git").join(file), "broken").unwrap();
            age(&top);
            let why = refused(h.look(&top));
            assert!(why.contains("couldn't confirm"), "{damaged}, {file}: {why}");
            assert!(big.exists());
        }
    }
}

/// A project or history of another kind right in a section, or in a project around it.
#[test]
fn a_project_inside_a_section_stays_whole() {
    let (place, proof, goes) = &caches()[0];
    let (h, top, file) = cache(place, proof, goes);
    git(&h.0.join("me"), &["init", "-q"]);
    let inner = top.join(r"_cacache\content-v2\sha512\0b");
    h.put(
        &format!(r"me\{place}\_cacache\content-v2\sha512\0b\1b\{ID}"),
        "mine",
    );
    git(&inner, &["init", "-q"]);
    age(&top);
    let seen = h.look(&top).unwrap();
    h.clear_looked(&seen).unwrap();
    assert!(!file.exists());
    assert_eq!(fs::read(inner.join("1b").join(ID)).unwrap(), b"mine");
    assert!(inner.join(r".git\HEAD").exists());
}

/// A person's whole user folder in Git says nothing against a build folder of a project in it,
/// unless it has some of its files. A submodule is the same with a `.git` file.
#[test]
fn build_folders_in_a_project_inside_another() {
    for (submodule, outer_knows) in [(false, false), (true, false), (false, true)] {
        let (h, modules) = Home::site();
        let (home, a) = (h.0.join("me"), h.0.join(r"me\Codex\a"));
        h.put(r"me\Codex\a\.gitignore", "node_modules/");
        let _ = fs::rename(a.join(".git"), h.0.join("before"));
        git(&home, &["init", "-q"]);
        if outer_knows {
            git(&home, &["add", "-f", "Codex/a/node_modules"]);
        }
        git(&a, &["init", "-q"]);
        git(&a, &["add", "package.json", ".gitignore"]);
        git(&a, &["commit", "-qm", "one"]);
        if submodule {
            git(&home, &["add", "Codex/a"]);
            let listed = git(&home, &["ls-files", "--stage"]);
            assert!(listed.starts_with("160000"), "{listed}");
        }
        age(&h.0.join("me"));
        let seen = h.look(&modules);
        match outer_knows {
            true => assert!(refused(seen).contains("Git tracks")),
            false => {
                h.clear_looked(&seen.unwrap()).unwrap();
                assert!(!modules.exists());
            }
        }
    }
}

/// Git then lists nothing for the folder, which is no answer about it.
#[test]
fn a_project_with_its_files_elsewhere_says_nothing() {
    // With this setting, the index has paths that start in `AppData` or `Codex`.
    let set = |h: &Home, files: &str, file: &Path| {
        let (me, files) = (h.0.join("me"), h.0.join("me").join(files));
        git(&me, &["init", "-q"]);
        git(&me, &["config", "core.worktree", files.to_str().unwrap()]);
        let git_dir = format!("--git-dir={}", me.join(".git").display());
        git(&files, &[&git_dir, "add", "-f", file.to_str().unwrap()]);
        fs::write(file, vec![8u8; BIG]).unwrap();
    };
    at_once(&caches(), |(place, proof, goes)| {
        let (h, top, file) = cache(place, proof, goes);
        set(&h, place.split('\\').next().unwrap(), &file);
        age(&top);
        refused(h.look(&top));
    });
    // A build folder in a project of its own, inside that one.
    let (h, modules) = Home::site();
    set(&h, "Codex", &modules.join(r"left\index.js"));
    age(&modules);
    refused(h.look(&modules));
}

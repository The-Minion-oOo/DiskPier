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

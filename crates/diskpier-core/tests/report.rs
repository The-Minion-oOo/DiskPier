#![cfg(windows)]
//! Every test builds made-up projects inside its own new temp folder.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

use diskpier_core::{
    Agent, Control, Item, Places, Report, Scan, Verdict,
    history::{self, Snapshot},
    report, scan,
};

const BIG: usize = 3 << 20;
const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";

/// Cargo ends names with a number like this.
const HASH: &str = "0123456789abcdef";

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "diskpier-report-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        let real = fs::canonicalize(path).unwrap();
        let plain = real
            .to_str()
            .unwrap()
            .trim_start_matches(r"\\?\")
            .to_owned();
        fs::create_dir(Path::new(&plain).join("me")).unwrap();
        Self(plain.into())
    }
    fn at(&self, path: &str) -> PathBuf {
        self.0.join("me").join(path)
    }
    fn put(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fn big(&self, path: &str) {
        self.put(path, vec![7u8; BIG]);
    }
    /// Stops this user from listing a folder while `f` runs.
    fn locked<T>(&self, path: &str, f: impl FnOnce() -> T) -> T {
        let user = std::env::var("USERNAME").unwrap();
        let set = |args: &[&str]| {
            let done = Command::new("icacls")
                .arg(self.at(path))
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success());
        };
        set(&["/deny", &format!("{user}:(RD)")]);
        let out = f();
        set(&["/remove:d", &user]);
        out
    }
    /// A website whose packages can be brought back.
    fn site(&self, project: &str) {
        self.put(&format!(r"{project}\package.json"), "{}");
        let lock = r#"{"packages":{"node_modules/a":{"version":"1.0.0"},
            "node_modules/@org/b":{"version":"2.0.0"}}}"#;
        self.put(&format!(r"{project}\package-lock.json"), lock);
        self.put(&format!(r"{project}\.gitignore"), "node_modules\n.next\n");
        self.commit(project);
        self.big(&format!(r"{project}\node_modules\a\index.js"));
        self.package(&format!(r"{project}\node_modules\a"), "a", "1.0.0");
    }
    fn package(&self, path: &str, name: &str, version: &str) {
        let about = format!(r#"{{"name":"{name}","version":"{version}"}}"#);
        self.put(&format!(r"{path}\package.json"), about);
    }
    fn git(&self, project: &str, args: &[&str]) {
        let done = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .arg("-C")
            .arg(self.at(project))
            .args(args)
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }
    fn commit(&self, project: &str) {
        self.git(project, &["init", "-q"]);
        self.git(project, &["add", "-A"]);
        self.git(project, &["commit", "-qm", "one"]);
    }
    fn rust(&self, project: &str) {
        self.put(&format!(r"{project}\Cargo.toml"), "[package]");
        self.put(
            &format!(r"{project}\.gitignore"),
            "target\nnode_modules\n.next\ndist\n",
        );
        self.commit(project);
        self.target(&format!(r"{project}\target"));
    }
    fn target(&self, target: &str) {
        self.put(&format!(r"{target}\CACHEDIR.TAG"), TAG);
        self.put(&format!(r"{target}\.rustc_info.json"), "{}");
        self.big(&format!(r"{target}\debug\deps\a.rlib"));
        let fingerprint = format!(r"{target}\debug\.fingerprint\a-{HASH}\lib-a");
        self.put(&fingerprint, "z");
    }
    fn places(&self) -> Places {
        let home = self.0.join("me");
        Places {
            local: home.join(r"AppData\Local"),
            roaming: home.join(r"AppData\Roaming"),
            system: vec![self.0.join("Windows")],
            synced: vec![self.0.join("Work files")],
            home,
        }
    }
    fn look(&self) -> (Scan, Report) {
        let places = self.places();
        let s = scan(&self.0, &Control::default()).unwrap();
        let r = report(&s, &places);
        assert_eq!(r.cause.len(), s.folders.len());
        (s, r)
    }
    fn snapshot(&self) -> Snapshot {
        let (s, r) = self.look();
        Snapshot::new(&s, &r)
    }
    fn item(&self, path: &str) -> Item {
        self.find(path)
            .unwrap_or_else(|| panic!("no label for {path}"))
    }
    fn find(&self, path: &str) -> Option<Item> {
        let path = self.at(path);
        self.look().1.items.into_iter().find(|i| i.path == path)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // Git makes some of its files read-only.
        let _ = Command::new("cmd")
            .args(["/c", "rd", "/s", "/q"])
            .arg(&self.0)
            .output();
    }
}

#[test]
fn a_cargo_folder_is_rebuildable() {
    let h = Home::new();
    h.rust(r"Codex\weather");
    let i = h.item(r"Codex\weather\target");
    assert_eq!(
        (i.verdict, &*i.project, i.agent),
        (Verdict::Rebuildable, "weather", None)
    );
    assert!(i.kept.is_empty(), "{:?}", i.kept);
    assert_eq!(i.warnings, ["This project has no online copy"]);
}

#[test]
fn a_folder_only_named_target_is_not() {
    let h = Home::new();
    h.put(r"Codex\a\Cargo.toml", "[package]");
    h.big(r"Codex\a\target\photos\me.jpg");
    assert!(h.find(r"Codex\a\target").is_none());
}

#[test]
fn a_faked_or_orphaned_cargo_folder_is_your_call() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.put(
        r"Codex\a\target\CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55\n# made by another tool",
    );
    assert_eq!(h.item(r"Codex\a\target").verdict, Verdict::YourCall);
    h.target(r"Codex\lost\target");
    assert_eq!(h.item(r"Codex\lost\target").verdict, Verdict::YourCall);
}

#[test]
fn files_git_tracks_are_never_rebuildable() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.put(r"Codex\a\target\notes.md", "mine");
    h.git(r"Codex\a", &["add", "-f", "target/notes.md"]);
    assert_eq!(h.item(r"Codex\a\target").verdict, Verdict::Keep);
}

#[test]
fn another_project_inside_is_your_call() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.put(r"Codex\a\target\debug\deps\inner\x.txt", "x");
    h.commit(r"Codex\a\target\debug\deps\inner");
    assert_eq!(h.item(r"Codex\a\target").verdict, Verdict::YourCall);
}

#[test]
fn a_broken_project_is_never_rebuildable() {
    let h = Home::new();
    h.rust(r"Codex\a");
    fs::write(h.at(r"Codex\a\.git\HEAD"), "broken").unwrap();
    assert_ne!(h.item(r"Codex\a\target").verdict, Verdict::Rebuildable);
}

#[test]
fn your_own_files_in_a_build_folder_are_kept() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.big(r"Codex\a\target\screenshots\one.png");
    h.put(r"Codex\a\target\notes.txt", "mine");
    h.big(r"Codex\a\target\release\bundle\setup.exe");
    h.put(r"Codex\a\target\release\deps\x.d", "x");
    h.put(r"Codex\a\target\release\app.exe", "x");
    h.put(r"Codex\a\target\release\app.d", "app.exe: main.rs");
    let i = h.item(r"Codex\a\target");
    let kept = names(&i);
    assert_eq!(kept, ["notes.txt", r"release\bundle", "screenshots"]);
    assert_eq!(i.verdict, Verdict::Rebuildable);
    assert!(
        (BIG as u64..BIG as u64 + 100_000).contains(&i.bytes),
        "{}",
        i.bytes
    );
}

#[test]
fn a_worktree_belongs_to_its_project_and_agent() {
    let h = Home::new();
    h.rust(r"Codex\weather");
    h.git(
        r"Codex\weather",
        &["worktree", "add", "-q", r".claude\worktrees\fix-radar"],
    );
    let place = r"Codex\weather\.claude\worktrees\fix-radar";
    h.target(&format!(r"{place}\target"));
    h.put(&format!(r"{place}\new.rs"), "unsaved");
    let i = h.item(&format!(r"{place}\target"));
    assert_eq!(
        (i.verdict, &*i.project, i.agent),
        (Verdict::Rebuildable, "weather", Some(Agent::ClaudeCode))
    );
    assert_eq!(i.warnings[0], "1 uncommitted file nearby");

    h.git(
        r"Codex\weather",
        &[
            "worktree",
            "add",
            "-q",
            h.at(r".codex\worktrees\ab12\weather").to_str().unwrap(),
        ],
    );
    h.target(r".codex\worktrees\ab12\weather\target");
    let i = h.item(r".codex\worktrees\ab12\weather\target");
    assert_eq!(
        (i.verdict, &*i.project, i.agent),
        (Verdict::Rebuildable, "weather", Some(Agent::Codex))
    );
}

#[test]
fn packages_need_a_lock_file_and_git() {
    let h = Home::new();
    let place = r"Claude\Projects\site\node_modules";
    h.site(r"Claude\Projects\site");
    let i = h.item(place);
    assert_eq!((i.verdict, &*i.project), (Verdict::Rebuildable, "site"));
    assert!(i.kept.is_empty(), "{:?}", i.kept);
    fs::remove_file(h.at(r"Claude\Projects\site\package-lock.json")).unwrap();
    assert_eq!(h.item(place).verdict, Verdict::YourCall);

    // Without Git it could be a program someone unpacked.
    h.put(r"Games\thing\package.json", "{}");
    h.put(r"Games\thing\package-lock.json", "{}");
    h.big(r"Games\thing\node_modules\a\index.js");
    assert_eq!(
        h.item(r"Games\thing\node_modules").verdict,
        Verdict::YourCall
    );
}

#[test]
fn packages_inside_an_app_are_left_alone() {
    let h = Home::new();
    h.site(r"Codex\real");
    for app in [
        r"AppData\Local\SomeApp",
        r".tool",
        r"..\other-person\AppData\Local\SomeApp",
        r"..\other-person\.tool",
    ] {
        h.site(app);
        assert!(h.find(&format!(r"{app}\node_modules")).is_none(), "{app}");
    }
    let found = h.look().1.items;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].verdict, Verdict::Rebuildable);
}

/// Some people keep their whole user folder in Git and ignore nearly all of it.
#[test]
fn packages_need_a_project_that_git_knows() {
    let h = Home::new();
    h.put(r"Tools\.gitignore", "*\n!.gitignore\n");
    h.commit("Tools");
    h.put(r"Tools\editor\package.json", "{}");
    let lock = r#"{"packages":{"node_modules/a":{}}}"#;
    h.put(r"Tools\editor\package-lock.json", lock);
    h.big(r"Tools\editor\node_modules\a\index.js");
    h.big(r"Tools\editor\.next\cache\a.bin");
    for name in ["node_modules", ".next"] {
        let item = h.item(&format!(r"Tools\editor\{name}"));
        assert_eq!(item.verdict, Verdict::YourCall, "{name}");
        assert!(item.why.iter().any(|w| w.contains("package.json")));
    }
}

#[test]
fn web_caches_need_git_to_ignore_them() {
    let h = Home::new();
    h.put(r"Codex\site\package.json", "{}");
    h.put(r"Codex\site\.gitignore", ".next\ndist\n");
    h.commit(r"Codex\site");
    h.big(r"Codex\site\.next\cache\a.js");
    h.big(r"Codex\site\.turbo\cache\a.js");
    h.big(r"Codex\site\dist\app-setup.exe");
    h.big(r"Codex\site\out\mine.psd");
    assert_eq!(h.item(r"Codex\site\.next").verdict, Verdict::Rebuildable);
    assert_eq!(h.item(r"Codex\site\.turbo").verdict, Verdict::YourCall);
    assert_eq!(h.item(r"Codex\site\dist").verdict, Verdict::YourCall);
    assert!(h.find(r"Codex\site\out").is_none());
}

#[test]
fn known_places_and_synced_folders() {
    let h = Home::new();
    for f in [
        r"Downloads\a.zip",
        r"AppData\Local\npm-cache\_cacache\content-v2\sha512\0a\1b\0123456789abcdef0123",
        r"AppData\Local\npm-cache\_npx\tool.js",
        r"AppData\Local\npm-cache\mine\a",
        r"AppData\Local\pip\cache\a",
        r".claude\projects\a",
        r"..\Windows\a",
    ] {
        h.big(f);
    }
    for f in ["OneDrive - Work", "Dropbox", r"..\Work files"] {
        h.site(&format!(r"{f}\site"));
    }
    let look = h.look().1.items;
    let of = |p: &str| {
        // `..` in a made-up path means the folder above the home folder.
        let p = p
            .strip_prefix(r"..\")
            .map_or_else(|| h.at(p), |p| h.0.join(p));
        look.iter().find(|i| i.path == p)
    };
    let verdict = |p| of(p).unwrap_or_else(|| panic!("{p}")).verdict;
    assert_eq!(verdict("Downloads"), Verdict::YourCall);
    assert_eq!(verdict(r".claude\projects"), Verdict::Keep);
    assert_eq!(verdict(r"..\Windows"), Verdict::Keep);
    for f in ["OneDrive - Work", "Dropbox", r"..\Work files"] {
        assert_eq!(verdict(f), Verdict::Keep, "{f}");
        assert!(of(&format!(r"{f}\site\node_modules")).is_none(), "{f}");
    }
    // A cache has to look like one, and only the tool's own parts of it go.
    assert_eq!(verdict(r"AppData\Local\pip\cache"), Verdict::YourCall);
    let npm = of(r"AppData\Local\npm-cache").unwrap();
    assert_eq!(
        (npm.verdict, names(npm)),
        (Verdict::Rebuildable, vec!["_npx".into(), "mine".into()])
    );
    assert_eq!(npm.bytes, BIG as u64);
}

/// What is kept, relative to the folder, in order.
fn names(i: &Item) -> Vec<String> {
    let name = |k: &diskpier_core::Kept| {
        k.path
            .strip_prefix(&i.path)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    };
    let mut names: Vec<String> = i.kept.iter().map(name).collect();
    names.sort_unstable();
    names
}

fn grown(h: &Home, old: &Snapshot, cause: &str) -> i64 {
    let (s, r) = h.look();
    let at = r
        .causes
        .iter()
        .position(|c| c == cause)
        .unwrap_or_else(|| panic!("no {cause}: {:?}", r.causes));
    history::growth(&s, &r, old)[at]
}

#[test]
fn history_says_who_grew_and_who_shrank() {
    let h = Home::new();
    h.rust(r"Codex\weather");
    h.big(r"Codex\recipes\old.bin");
    h.big(r"Codex\recipes\gone\older.bin");
    let old = h.snapshot();
    let (near, big) = (100_000, BIG as i64);
    assert_eq!(grown(&h, &old, "weather"), 0);
    h.big(r"Codex\weather\target\debug\deps\b.rlib");
    fs::remove_dir_all(h.at(r"Codex\recipes\gone")).unwrap();
    assert!((grown(&h, &old, "weather") - big).abs() < near);
    assert!((grown(&h, &old, "recipes") + big).abs() < near);
}

#[test]
fn a_chosen_number_of_days_uses_an_older_scan_or_file_dates() {
    let h = Home::new();
    h.rust(r"Codex\weather");
    let mut old = h.snapshot();
    old.at -= 20 * 86400;
    let folder = h.at("history");
    history::save(&folder, "C-1", &old).unwrap();
    h.big(r"Codex\weather\target\debug\deps\b.rlib");
    let (s, r) = h.look();
    let own = |days| {
        let [.., own] = history::periods(&s, &r, &folder, "C-1", days);
        let own = own.unwrap();
        (own.since, own.grown.iter().sum::<i64>())
    };
    // The scan from 20 days ago is old enough for 14 days, but not for 30.
    let (since, grown) = own(14);
    assert_eq!(since, Some(old.at));
    assert!(
        (BIG as i64..BIG as i64 + 1_000_000).contains(&grown),
        "{grown}"
    );
    // Everything here was made today.
    assert_eq!(own(30), (None, s.folders[0].total as i64));
}

/// A scan that was cut short, or a drive that went bad.
#[test]
fn a_damaged_scan_is_skipped_for_an_older_one() {
    let h = Home::new();
    h.rust(r"Codex\weather");
    let folder = h.at("history");
    let mut old = h.snapshot();
    let now = old.at;
    let days_ago = |n: i64| now - n * 86400;
    for n in [20, 10, 9] {
        old.at = days_ago(n);
        history::save(&folder, "C-1", &old).unwrap();
    }
    let week = |h: &Home| {
        let (s, r) = h.look();
        let [_, last, week, _] = history::periods(&s, &r, &folder, "C-1", 30);
        (last.and_then(|p| p.since), week.unwrap().since)
    };
    assert_eq!(week(&h), (Some(days_ago(9)), Some(days_ago(9))));
    let file = |n| folder.join(format!("C-1-{}.dph", days_ago(n)));
    fs::write(file(9), "").unwrap();
    let whole = fs::read(file(10)).unwrap();
    fs::write(file(10), &whole[..whole.len() / 2]).unwrap();
    // What a scan left behind when it was ended while saving doesn't count as one.
    fs::write(folder.join("C-1.tmp"), &whole).unwrap();
    assert_eq!(week(&h), (Some(days_ago(20)), Some(days_ago(20))));
    fs::write(file(20), "x").unwrap();
    assert_eq!(week(&h), (None, None), "then file dates have to do");
}

#[test]
fn file_dates_say_what_is_new_today() {
    let h = Home::new();
    h.big(r"Codex\a\new.bin");
    let (s, _) = h.look();
    let today: u64 = s
        .folders
        .iter()
        .flat_map(|f| &f.recent)
        .filter(|d| d.0 == 0)
        .map(|d| d.1)
        .sum();
    assert_eq!(today, s.folders[0].total);
}

#[test]
fn history_files_survive_a_round_trip_and_damage_is_noticed() {
    let h = Home::new();
    h.big(r"Codex\ünï 📁\a.bin");
    let snapshot = h.snapshot();
    assert_eq!(
        snapshot.folders.iter().map(|f| f.2).sum::<u64>(),
        h.look().0.folders[0].total
    );
    let folder = h.at("history");
    let file = history::save(&folder, "C-1", &snapshot).unwrap();
    assert_eq!(history::load(&folder, "C-1", snapshot.at), Some(snapshot));
    let at: i64 = file.file_stem().unwrap().to_str().unwrap()[4..]
        .parse()
        .unwrap();
    let good = fs::read(&file).unwrap();
    for n in 0..good.len() {
        let mut bad = good.clone();
        bad[n] ^= 0x55;
        fs::write(&file, &bad).unwrap();
        assert_eq!(history::load(&folder, "C-1", at), None, "byte {n}");
        fs::write(&file, &good[..n]).unwrap();
        assert_eq!(history::load(&folder, "C-1", at), None, "cut at {n}");
    }
}

#[test]
fn pruning_keeps_the_right_scans_and_nothing_else_is_touched() {
    let h = Home::new();
    let folder = h.at("history");
    let (day, now) = (86_400, 1_800_000_000i64);
    fs::create_dir_all(&folder).unwrap();
    let name = |at: i64| folder.join(format!("C-1-{at}.dph"));
    for n in 0..300 * 4 {
        fs::write(name(now - n * day / 4), "x").unwrap();
    }
    let others = [
        "D-1-5.dph",
        "C-2-5.dph",
        "C-1-notes.dph",
        "C-1-5.txt",
        "photo.jpg",
    ]
    .map(|n| folder.join(n));
    others.iter().for_each(|o| fs::write(o, "x").unwrap());
    history::prune(&folder, "C-1", now, 0);
    let left = history::times(&folder, "C-1");
    let count = |from: i64, to: i64| {
        left.iter()
            .filter(|t| (from * day..to * day).contains(&(now - **t)))
            .count()
    };
    assert_eq!(count(0, 2), 8);
    assert!((27..=29).contains(&count(2, 30)), "{}", count(2, 30));
    assert!((22..=24).contains(&count(30, 189)), "{}", count(30, 189));
    assert_eq!(count(189, 999), 0);
    assert!(others.iter().all(|o| o.exists()));
    assert_eq!(history::prune(&folder, "C-1", now, 0), 0);
}

/// Found on a real PC: a packaged app carries its own `node_modules`.
#[test]
fn packages_without_a_package_list_beside_them_are_your_call() {
    let h = Home::new();
    h.put(r"Codex\site\package.json", "{}");
    h.put(r"Codex\site\package-lock.json", "{}");
    h.put(r"Codex\site\.gitignore", "node_modules\n");
    h.commit(r"Codex\site");
    h.big(r"Codex\site\assets\runtime\node_modules\a.wasm");
    h.put(r"Codex\site\sub\package.json", "{}");
    h.big(r"Codex\site\sub\node_modules\a.js");
    assert_eq!(
        h.item(r"Codex\site\assets\runtime\node_modules").verdict,
        Verdict::YourCall
    );
    assert_eq!(
        h.item(r"Codex\site\sub\node_modules").verdict,
        Verdict::YourCall
    );
}

/// Also found on a real PC: an installed app that is a Git project.
#[test]
fn an_installed_app_from_git_is_left_alone() {
    let h = Home::new();
    let app = r"AppData\Local\agent\app";
    h.put(&format!(r"{app}\package.json"), "{}");
    h.put(&format!(r"{app}\package-lock.json"), "{}");
    h.put(&format!(r"{app}\.gitignore"), "node_modules\n");
    h.commit(app);
    h.big(&format!(r"{app}\node_modules\a.js"));
    h.rust(r"AppData\Local\tool");
    assert!(h.find(&format!(r"{app}\node_modules")).is_none());
    assert_eq!(
        h.item(r"AppData\Local\tool\target").verdict,
        Verdict::YourCall
    );
}

#[test]
fn folders_git_does_not_ignore_are_your_call() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.put(r"Codex\a\package.json", "{}");
    h.put(r"Codex\a\package-lock.json", "{}");
    h.big(r"Codex\a\node_modules\a.js");
    fs::remove_file(h.at(r"Codex\a\.gitignore")).unwrap();
    assert_eq!(h.item(r"Codex\a\target").verdict, Verdict::YourCall);
    assert_eq!(h.item(r"Codex\a\node_modules").verdict, Verdict::YourCall);
}

#[test]
fn a_build_folder_with_nothing_left_to_clear_is_not_listed() {
    let h = Home::new();
    h.rust(r"Codex\a");
    fs::remove_dir_all(h.at(r"Codex\a\target\debug")).unwrap();
    h.big(r"Codex\a\target\release\app.exe");
    assert!(h.find(r"Codex\a\target").is_none());
}

/// Found on a real PC: Codex removed the worktree but left test files behind.
#[test]
fn a_leftover_worktree_is_named_after_its_project() {
    let h = Home::new();
    h.rust(r"Claude\Projects\NotePier");
    for (folder, project) in [
        ("notepier-v053-release", "NotePier"),
        ("notepiercing-photos", "notepiercing-photos"),
        ("other-thing", "other-thing"),
    ] {
        let place = format!(r".codex\worktrees\{folder}\check");
        h.put(&format!(r"{place}\Cargo.toml"), "[package]");
        h.target(&format!(r"{place}\target"));
        let i = h.item(&format!(r"{place}\target"));
        assert_eq!((&*i.project, i.agent), (project, Some(Agent::Codex)));
    }
}

#[test]
fn a_project_in_a_folder_named_codex_uses_the_name_above() {
    let h = Home::new();
    h.rust(r"Claude\Projects\Sourcing Tool\Codex");
    h.rust(r"Codex\web");
    assert_eq!(
        h.item(r"Claude\Projects\Sourcing Tool\Codex\target")
            .project,
        "Sourcing Tool"
    );
    assert_eq!(h.item(r"Codex\web\target").project, "web");
    h.rust(r"Documents\Codex");
    assert_eq!(
        h.item(r"Documents\Codex\target").project,
        "Codex (in Documents)"
    );
}

#[test]
fn every_kind_of_git_project_is_asked() {
    let h = Home::new();
    // A project that keeps its packages in Git on purpose.
    h.put(r"Codex\orig\package.json", "{}");
    h.put(r"Codex\orig\package-lock.json", "{}");
    h.big(r"Codex\orig\node_modules\patched\index.js");
    h.put(r"Codex\orig\node_modules\patched\package.json", "{}");
    h.commit(r"Codex\orig");
    h.git("Codex", &["clone", "-q", "--bare", "orig", "bare.git"]);
    h.git(
        r"Codex\bare.git",
        &["worktree", "add", "-q", r"..\wt", "main"],
    );
    h.git(
        "Codex",
        &[
            "clone",
            "-q",
            "--separate-git-dir",
            "sep.gitdir",
            "orig",
            "sep",
        ],
    );
    h.git("Codex", &["clone", "-q", "orig", "junc"]);
    fs::rename(h.at(r"Codex\junc\.git"), h.at(r"Codex\junc-gitdir")).unwrap();
    let mut link = Command::new("cmd");
    link.args(["/c", "mklink", "/J"])
        .arg(h.at(r"Codex\junc\.git"))
        .arg(h.at(r"Codex\junc-gitdir"));
    assert!(link.output().unwrap().status.success());
    for project in ["orig", "wt", "sep", "junc"] {
        let i = h.item(&format!(r"Codex\{project}\node_modules"));
        assert_eq!(i.verdict, Verdict::Keep, "{project}: {:?}", i.why);
    }
    // A `.git` that leads nowhere proves nothing.
    h.site(r"Codex\lost");
    let git = h.at(r"Codex\lost\.git");
    assert!(
        Command::new("cmd")
            .args(["/c", "rd", "/s", "/q"])
            .arg(&git)
            .status()
            .unwrap()
            .success()
    );
    fs::write(git, "gitdir: C:/nowhere/at/all").unwrap();
    assert_eq!(
        h.item(r"Codex\lost\node_modules").verdict,
        Verdict::YourCall
    );
}

#[test]
fn a_scan_that_starts_inside_a_project_still_asks_git() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.put(r"Codex\a\sub\Cargo.toml", "[package]");
    h.target(r"Codex\a\sub\target");
    h.git(r"Codex\a", &["add", "-f", "sub/target/CACHEDIR.TAG"]);
    let s = scan(&h.at(r"Codex\a\sub"), &Control::default()).unwrap();
    let r = report(&s, &h.places());
    assert_eq!((r.items.len(), r.items[0].verdict), (1, Verdict::Keep));
}

#[test]
fn capitals_do_not_hide_files_git_tracks() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.put(r"Codex\a\target\debug\deps\golden.rlib", "on purpose");
    h.git(r"Codex\a", &["add", "-f", "target/debug/deps/golden.rlib"]);
    h.git(r"Codex\a", &["commit", "-qm", "two"]);
    fs::rename(h.at(r"Codex\a\target"), h.at(r"Codex\a\Target")).unwrap();
    assert_eq!(h.item(r"Codex\a\Target").verdict, Verdict::Keep);
}

#[test]
fn folders_that_cannot_be_read_are_your_call() {
    let h = Home::new();
    h.rust(r"Codex\a");
    h.site(r"Codex\site");
    for (folder, inside) in [
        (r"Codex\a\target", "debug\\private"),
        (r"Codex\site\node_modules", "a"),
    ] {
        h.big(&format!(r"{folder}\{inside}\thesis.docx"));
        h.big(&format!(r"{folder}\debug\deps\b.rlib"));
        let i = h.locked(&format!(r"{folder}\{inside}"), || h.item(folder));
        assert_eq!(i.verdict, Verdict::YourCall, "{folder}");
    }
}

#[test]
fn small_empty_and_secret_files_are_kept_too() {
    let h = Home::new();
    h.rust(r"Codex\a");
    let t = r"Codex\a\target";
    let yours = [
        r"debug\deps\id_rsa",
        r"debug\examples\.env",
        r"debug\examples\result.csv",
        r"doc\prod.pem",
        r"drafts\empty.md",
        r"notes\todo.txt",
        r"tmp\wallet.kdbx",
    ];
    for f in yours {
        h.put(
            &format!(r"{t}\{f}"),
            if f.contains("empty") { "" } else { "mine" },
        );
    }
    for f in [
        r"debug\examples\demo.exe",
        r"debug\examples\demo.d",
        r"debug\build\ssl-0123456789abcdef\out\test.pem",
    ] {
        h.put(&format!(r"{t}\{f}"), "made by cargo");
    }
    fs::create_dir_all(h.at(&format!(r"{t}\nothing-in-here"))).unwrap();
    let i = h.item(t);
    assert_eq!(i.verdict, Verdict::Rebuildable, "{:?}", i.why);
    assert_eq!(
        names(&i),
        [
            yours[0], yours[1], yours[2], yours[3], "drafts", "notes", "tmp"
        ]
    );
}

#[test]
fn things_put_among_packages_are_kept() {
    let h = Home::new();
    h.site(r"Codex\site");
    let n = r"Codex\site\node_modules";
    h.package(&format!(r"{n}\@org\b"), "@org/b", "2.0.0");
    for f in [r".bin\tool.cmd", ".package-lock.json"] {
        h.put(&format!(r"{n}\{f}"), "{}");
    }
    for f in [r"my notes\a.txt", r"@org\mine\a.txt", ".env", "todo.txt"] {
        h.put(&format!(r"{n}\{f}"), "mine");
    }
    assert_eq!(
        names(&h.item(n)),
        [".env", r"@org\mine", "my notes", "todo.txt"]
    );
}

/// Labelling must not run anything a downloaded project asks Git to run.
#[test]
fn a_projects_own_commands_never_run() {
    let h = Home::new();
    h.put(r"Codex\a\data.txt", "one");
    h.rust(r"Codex\a");
    let mark = h.0.join("RAN.txt").to_str().unwrap().replace('\\', "/");
    let run = format!("sh -c 'echo ran > \"{mark}\"; cat'");
    h.put(
        r"Codex\a\.gitattributes",
        "*.txt filter=x.y\n*.toml filter=Z\n",
    );
    for (name, value) in [
        ("filter.x.y.clean", &*run),
        ("filter.Z.process", &run),
        ("filter.Z.required", "true"),
        ("core.fsmonitor", &run),
    ] {
        h.git(r"Codex\a", &["config", name, value]);
    }
    h.put(r"Codex\a\data.txt", "two");
    h.put(r"Codex\a\Cargo.toml", "[package] ");
    let i = h.item(r"Codex\a\target");
    assert_eq!(i.verdict, Verdict::Rebuildable);
    assert_eq!(i.warnings[0], "3 uncommitted files nearby");
    assert!(!Path::new(&mark).exists(), "a command from the project ran");
}

/// Windows drops a dot at the end of a name, which leads to the folder beside it.
#[test]
fn a_folder_ending_in_a_dot_is_not_mistaken_for_another() {
    let h = Home::new();
    let odd = |p: &str| PathBuf::from(format!(r"\\?\{}", h.at(p).display()));
    h.rust(r"Codex\a");
    fs::create_dir_all(odd(r"Codex\a.\target\debug\deps")).unwrap();
    for (f, data) in [
        ("CACHEDIR.TAG", TAG.as_bytes()),
        (".rustc_info.json", b"{}"),
        (r"debug\deps\a.rlib", &[7; BIG]),
        ("my-only-copy.txt", b"mine"),
    ] {
        fs::write(odd(&format!(r"Codex\a.\target\{f}")), data).unwrap();
    }
    fs::write(odd(r"Codex\a.\Cargo.toml"), "[package]").unwrap();
    let found = h.look().1.items;
    let of = |p: &str| {
        found
            .iter()
            .find(|i| i.path.to_str().unwrap().ends_with(p))
            .unwrap()
            .verdict
    };
    assert_eq!(
        (of(r"\a.\target"), of(r"\a\target")),
        (Verdict::YourCall, Verdict::Rebuildable)
    );
    fs::remove_dir_all(odd(r"Codex\a.")).unwrap();
}

#[test]
fn nothing_changed_means_no_growth() {
    let h = Home::new();
    for n in 0..30 {
        h.put(
            &format!(r"AppData\Local\app{n}\data.bin"),
            vec![7u8; 600_000],
        );
        h.put(
            &format!(r"Codex\small\deep\app{n}\data.bin"),
            vec![7u8; 9000],
        );
    }
    h.rust(r"Codex\small\inner\thing");
    let (s, r) = h.look();
    let grown = history::growth(&s, &r, &Snapshot::new(&s, &r));
    assert!(grown.iter().all(|g| *g == 0), "{grown:?}");
}

#[test]
fn two_projects_with_one_name_stay_apart() {
    let h = Home::new();
    h.rust(r"Codex\client-a\site");
    h.rust(r"Codex\client-b\site");
    h.rust(r"Codex\NotePier");
    h.big(r"AppData\Local\NotePier\data");
    let mut names: Vec<_> = h.look().1.items.into_iter().map(|i| i.project).collect();
    names.sort_unstable();
    assert_eq!(names.remove(0), "NotePier");
    assert_eq!(names, ["site (in client-a)", "site (in client-b)"]);
}

/// Cargo 1.100 no longer keeps `deps` and `.fingerprint` in the profile folder.
#[test]
fn the_newer_cargo_layout_is_recognised() {
    let h = Home::new();
    h.rust(r"Codex\a");
    let t = r"Codex\a\target";
    fs::remove_dir_all(h.at(&format!(r"{t}\debug"))).unwrap();
    h.put(&format!(r"{t}\debug\.cargo-build-lock"), "");
    h.big(&format!(r"{t}\debug\build\demo\{HASH}\out\libdemo.rlib"));
    h.put(
        &format!(r"{t}\debug\build\ssl\{HASH}\out\sample.pem"),
        "sample",
    );
    h.put(&format!(r"{t}\debug\notes.txt"), "mine");
    let i = h.item(t);
    assert_eq!(
        (i.verdict, names(&i)),
        (Verdict::Rebuildable, vec![r"debug\notes.txt".into()])
    );
}

impl Home {
    /// An Android app after a build, with things a person or an agent left in `build`.
    fn android(&self, project: &str) {
        self.put(&format!(r"{project}\app\build.gradle.kts"), "plugins {}");
        self.put(&format!(r"{project}\.gitignore"), "build\n");
        self.commit(project);
        let b = format!(r"{project}\app\build");
        self.big(&format!(r"{b}\intermediates\dex\debug\classes.dex"));
        let res = r"packaged_res\debug\packageDebugResources\drawable";
        self.put(&format!(r"{b}\intermediates\{res}\icon.png"), "copied");
        self.put(&format!(r"{b}\kotlin\compileDebug\a.bin"), "z");
        self.put(&format!(r"{b}\tmp\jar\MANIFEST.MF"), "z");
        self.put(&format!(r"{b}\tmp\expandedArchives\lib\LICENSE.txt"), "z");
        self.big(&format!(r"{b}\outputs\apk\debug\app.apk"));
        self.put(&format!(r"{b}\outputs\mapping\release\mapping.txt"), "z");
        self.put(&format!(r"{b}\reports\tests\index.html"), "z");
        self.put(&format!(r"{b}\visual-qa\home.png"), "mine");
        self.put(&format!(r"{b}\tmp\shots\one.png"), "mine");
        self.put(&format!(r"{b}\todo.txt"), "mine");
    }
    fn dotnet(&self, project: &str) {
        self.put(&format!(r"{project}\Shop.csproj"), "<Project/>");
        self.put(&format!(r"{project}\.gitignore"), "bin\nobj\n");
        self.commit(project);
        self.put(&format!(r"{project}\obj\project.assets.json"), "{}");
        self.put(&format!(r"{project}\obj\Shop.csproj.nuget.g.props"), "z");
        self.big(&format!(r"{project}\obj\Debug\net10.0\Shop.dll"));
        self.big(&format!(r"{project}\bin\Debug\net10.0\Shop.dll"));
    }
}

#[test]
fn a_gradle_build_folder_goes_but_apps_and_notes_stay() {
    let h = Home::new();
    h.android(r"Codex\phone");
    let i = h.item(r"Codex\phone\app\build");
    assert_eq!(
        (i.verdict, &*i.project, i.what),
        (Verdict::Rebuildable, "phone", "Gradle build files")
    );
    assert_eq!(
        names(&i),
        [
            "outputs",
            "reports",
            r"tmp\shots\one.png",
            "todo.txt",
            "visual-qa"
        ]
    );
    // The app itself isn't in the number that is promised.
    assert!(i.bytes < BIG as u64 + 100_000, "{}", i.bytes);
}

#[test]
fn a_gradle_build_folder_without_proof_is_not_rebuildable() {
    let h = Home::new();
    // Not in Git at all.
    h.android(r"Codex\a");
    let _ = Command::new("cmd")
        .args(["/c", "rd", "/s", "/q"])
        .arg(h.at(r"Codex\a\.git"))
        .output();
    // Git isn't set to ignore it.
    h.android(r"Codex\b");
    h.put(r"Codex\b\.gitignore", "");
    // Git doesn't have the project file.
    h.android(r"Codex\c");
    h.git(
        r"Codex\c",
        &["rm", "-q", "--cached", "app/build.gradle.kts"],
    );
    // Something that looks like a key.
    h.android(r"Codex\d");
    h.put(r"Codex\d\app\build\intermediates\upload.jks", "key");
    for p in ["a", "b", "c", "d"] {
        let i = h.item(&format!(r"Codex\{p}\app\build"));
        assert_eq!(i.verdict, Verdict::YourCall, "{p}: {:?}", i.why);
    }
    // Git tracks a file in it.
    h.android(r"Codex\e");
    h.git(r"Codex\e", &["add", "-f", "app/build/todo.txt"]);
    assert_eq!(h.item(r"Codex\e\app\build").verdict, Verdict::Keep);
    // Only the name fits.
    h.put(r"Codex\f\build.gradle", "");
    h.put(r"Codex\f\.gitignore", "build\n");
    h.commit(r"Codex\f");
    h.big(r"Codex\f\build\photos\me.jpg");
    let i = h.item(r"Codex\f\build");
    assert_eq!((i.verdict, i.what), (Verdict::YourCall, "Finished builds"));
    h.big(r"Codex\g\build\intermediates\me.jpg");
    assert!(h.find(r"Codex\g\build").is_none());
}

#[test]
fn dotnet_obj_is_rebuildable_and_bin_is_your_call() {
    let h = Home::new();
    h.dotnet(r"Codex\shop");
    for f in [r"notes\a.txt", "todo.txt"] {
        h.put(&format!(r"Codex\shop\obj\{f}"), "mine");
    }
    let i = h.item(r"Codex\shop\obj");
    assert_eq!((i.verdict, &*i.project), (Verdict::Rebuildable, "shop"));
    assert_eq!(names(&i), ["notes", "todo.txt"]);
    // A program can keep its database next to itself.
    assert_eq!(h.item(r"Codex\shop\bin").verdict, Verdict::YourCall);

    // Unity writes its own project files, which people don't put in Git.
    h.dotnet(r"Codex\game");
    h.git(r"Codex\game", &["rm", "-q", "--cached", "Shop.csproj"]);
    h.dotnet(r"Codex\odd");
    fs::remove_file(h.at(r"Codex\odd\obj\project.assets.json")).unwrap();
    for p in ["game", "odd"] {
        let i = h.item(&format!(r"Codex\{p}\obj"));
        assert_eq!(i.verdict, Verdict::YourCall, "{p}: {:?}", i.why);
    }
    h.big(r"Codex\models\obj\chair.obj");
    h.big(r"Codex\models\bin\chair.bin");
    assert!(h.find(r"Codex\models\obj").is_none() && h.find(r"Codex\models\bin").is_none());
}

#[test]
fn gradle_nuget_and_go_caches_are_known_by_place_and_layout() {
    let h = Home::new();
    let gradle = r".gradle\caches";
    h.put(
        &format!(r"{gradle}\CACHEDIR.TAG"),
        "# This file is a cache directory tag created by Gradle.",
    );
    let jar = format!(r"org.left\left\1.0.0\{HASH}{HASH}01234567\left-1.0.0.jar");
    h.big(&format!(r"{gradle}\modules-2\files-2.1\{jar}"));
    h.put(&format!(r"{gradle}\9.9.4\fileHashes\a.bin"), "z");
    h.put(&format!(r"{gradle}\my-jars\a.jar"), "mine");
    let build = r"AppData\Local\go-build";
    h.put(
        &format!(r"{build}\README"),
        "This directory holds cached build artifacts from the Go build system.\n",
    );
    h.big(&format!(r"{build}\0a\0a{HASH}-d"));
    h.put(&format!(r"{build}\trim.txt"), "1");
    h.put(&format!(r"{build}\fuzz\example.com\FuzzA\1"), "found");
    let modules = r"go\pkg\mod";
    h.big(&format!(r"{modules}\cache\download\a.zip"));
    h.put(&format!(r"{modules}\github.com\a\b@v1.0.0\a.go"), "z");
    h.put(&format!(r"{modules}\notes\a.txt"), "mine");
    let nuget = r".nuget\packages";
    let from = |s: &str| format!("{{\r\n  \"version\": 2,\r\n  \"source\": \"{s}\"\r\n}}");
    let web = from("https://api.nuget.org/v3/index.json");
    h.big(&format!(r"{nuget}\left\1.0.0\left.dll"));
    h.put(&format!(r"{nuget}\left\1.0.0\.nupkg.metadata"), &web);
    h.put(&format!(r"{nuget}\mixed\1.0.0\.nupkg.metadata"), &web);
    h.put(
        &format!(r"{nuget}\mixed\1.0.1\.nupkg.metadata"),
        from(r"D:\\my packages"),
    );
    h.put(&format!(r"{nuget}\old\1.0.0\old.dll"), "z");

    for (place, stays) in [
        (gradle, vec!["my-jars"]),
        (build, vec!["fuzz"]),
        (modules, vec!["notes"]),
        (nuget, vec!["mixed", "old"]),
    ] {
        let i = h.item(place);
        assert_eq!(i.verdict, Verdict::Rebuildable, "{place}: {:?}", i.why);
        assert_eq!(names(&i), stays, "{place}");
    }

    // The same places, but not what these tools leave there.
    fs::remove_file(h.at(&format!(r"{gradle}\CACHEDIR.TAG"))).unwrap();
    h.put(&format!(r"{build}\README"), "My notes");
    fs::remove_dir_all(h.at(&format!(r"{modules}\cache"))).unwrap();
    h.big(&format!(r"{modules}\github.com\a\b@v1.0.0\b.go"));
    for place in [gradle, build, modules] {
        assert_eq!(h.item(place).verdict, Verdict::YourCall, "{place}");
    }
}

#[test]
fn cursor_worktrees_belong_to_their_project() {
    let h = Home::new();
    h.rust(r"Codex\weather");
    for (place, who) in [
        (r".cursor\worktrees\weather\x7k", Agent::Cursor),
        (r".grok\worktrees\weather\fix-radar", Agent::GrokBuild),
    ] {
        let at = h.at(place);
        h.git(
            r"Codex\weather",
            &["worktree", "add", "-q", at.to_str().unwrap()],
        );
        h.target(&format!(r"{place}\target"));
        // Its own programs are no project.
        h.site(&format!(
            r"{}\extensions\tool",
            place.split('\\').next().unwrap()
        ));
        let i = h.item(&format!(r"{place}\target"));
        assert_eq!(
            (i.verdict, &*i.project, i.agent),
            (Verdict::Rebuildable, "weather", Some(who))
        );
    }
    let all = h.look().1.items;
    assert!(all.iter().all(|i| !i.path.ends_with(r"tool\node_modules")));

    // Git no longer knows this one, so only its folder says whose it was.
    let place = r".cursor\worktrees\weather\gone";
    h.put(&format!(r"{place}\Cargo.toml"), "[package]");
    h.target(&format!(r"{place}\target"));
    let i = h.item(&format!(r"{place}\target"));
    assert_eq!((&*i.project, i.agent), ("weather", Some(Agent::Cursor)));
}

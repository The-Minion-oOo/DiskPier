#![cfg(windows)]
//! Every test works inside its own new folder in the temp directory.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

use diskpier_core::{Control, Scan, scan};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "diskpier-test-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        // The long form lets tests make paths over 260 characters.
        Self(fs::canonicalize(path).unwrap())
    }
    fn file(&self, path: &str, bytes: usize) -> PathBuf {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![7u8; bytes]).unwrap();
        path
    }
    fn scan(&self) -> Scan {
        scan(&self.0, &Control::default()).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn total(scan: &Scan, name: &str) -> u64 {
    scan.folders
        .iter()
        .find(|f| &*f.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .total
}

fn junction(link: &Path, target: &Path) {
    let plain = |p: &Path| p.to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
    let done = Command::new("cmd")
        .args(["/c", "mklink", "/J", &plain(link), &plain(target)])
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[test]
fn adds_up_folders_inside_folders() {
    let t = Temp::new();
    t.file(r"a\one.bin", 100_000);
    t.file(r"a\b\two.bin", 200_000);
    t.file(r"c\three.bin", 50_000);
    let s = t.scan();
    assert_eq!(s.files, 3);
    assert_eq!(s.folders.len(), 4);
    assert!((200_000..210_000).contains(&total(&s, "b")));
    assert!((300_000..315_000).contains(&total(&s, "a")));
    assert_eq!(s.folders[0].total, total(&s, "a") + total(&s, "c"));
}

#[test]
fn a_file_with_two_names_counts_once_and_always_in_the_same_place() {
    let t = Temp::new();
    let first = t.file(r"apple\data.bin", 300_000);
    fs::create_dir(t.0.join("zebra")).unwrap();
    fs::hard_link(first, t.0.join(r"zebra\same.bin")).unwrap();
    for _ in 0..40 {
        let s = t.scan();
        assert!((300_000..310_000).contains(&total(&s, "apple")));
        assert_eq!(total(&s, "zebra"), 0);
        assert_eq!(s.repeated, total(&s, "apple"));
    }
}

#[test]
fn never_follows_a_junction() {
    let (t, outside) = (Temp::new(), Temp::new());
    outside.file("big.bin", 500_000);
    t.file("small.bin", 10_000);
    junction(&t.0.join("link"), &outside.0);
    junction(&t.0.join("loop"), &t.0);
    let s = t.scan();
    assert_eq!((s.links, s.files, s.folders.len()), (2, 1, 1));
    assert!(s.folders[0].total < 20_000);
}

#[test]
fn reads_long_paths_and_unusual_names() {
    let t = Temp::new();
    let deep = vec![format!("{}x", "long folder name ".repeat(6)); 5].join("\\");
    t.file(&format!(r"{deep}\ünïcode 日本 📁\file.bin"), 90_000);
    t.file(r"trailing dot.\file.bin", 90_000);
    let s = t.scan();
    assert_eq!(s.files, 2);
    assert!(total(&s, "ünïcode 日本 📁") >= 90_000);
    assert!(total(&s, "trailing dot.") >= 90_000);
    assert!(
        s.folders
            .iter()
            .enumerate()
            .any(|(i, _)| s.path(i).len() > 400)
    );
}

#[test]
fn compressed_files_use_their_real_size() {
    let t = Temp::new();
    let file = t.file(r"packed\zeros.bin", 4_000_000);
    let plain = file
        .to_str()
        .unwrap()
        .trim_start_matches(r"\\?\")
        .to_owned();
    let done = Command::new("compact")
        .args(["/c", "/exe:xpress4k", &plain])
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    let size = total(&t.scan(), "packed");
    assert!(size > 0 && size < 1_000_000, "{size}");
}

#[test]
fn says_when_a_folder_cannot_be_read() {
    let t = Temp::new();
    t.file(r"open\a.bin", 20_000);
    t.file(r"locked\b.bin", 20_000);
    let locked =
        t.0.join("locked")
            .to_str()
            .unwrap()
            .trim_start_matches(r"\\?\")
            .to_owned();
    let user = std::env::var("USERNAME").unwrap();
    let run = |args: &[&str]| {
        assert!(
            Command::new("icacls")
                .arg(&locked)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    run(&["/deny", &format!("{user}:(RD)")]);
    let s = t.scan();
    run(&["/remove:d", &user]);
    let f = s.folders.iter().find(|f| &*f.name == "locked").unwrap();
    assert!(f.unreadable && f.total == 0);
    assert!(total(&s, "open") >= 20_000);
}

#[test]
fn a_stopped_scan_gives_no_result() {
    let t = Temp::new();
    let control = Control::default();
    control.stop();
    assert_eq!(
        scan(&t.0, &control).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
}

#[test]
fn a_missing_folder_or_a_file_is_an_error() {
    let t = Temp::new();
    let file = t.file("a.bin", 10);
    assert!(scan(&t.0.join("nope"), &Control::default()).is_err());
    assert_eq!(
        scan(&file, &Control::default()).unwrap_err().kind(),
        io::ErrorKind::NotADirectory
    );
}

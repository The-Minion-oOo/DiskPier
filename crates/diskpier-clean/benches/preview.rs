//! How long a preview of one `node_modules` takes, alone and with ten other websites
//! beside it. Run it with `cargo bench -p diskpier-clean`.
//!
//! Everything is made up and lies in a new temp folder.

use std::{
    env, fs,
    fs::{FileTimes, OpenOptions},
    os::windows::fs::{FileTimesExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{self, Command},
    time::{Duration, Instant, SystemTime},
};

use diskpier_clean::preview;
use diskpier_core::Places;

const TIMES: usize = 6;
const PACKAGES: usize = 300;
const FILES: usize = 20;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let mut rd = Command::new("cmd");
        let _ = rd.args(["/c", "rd", "/s", "/q"]).arg(&self.0).output();
    }
}

fn put(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

/// Only what wasn't touched for ten minutes can be cleared.
fn age(path: &Path) {
    let then = SystemTime::now() - Duration::from_secs(3 * 86_400);
    if path.is_dir() {
        for e in fs::read_dir(path).unwrap() {
            age(&e.unwrap().path());
        }
    }
    let mut open = OpenOptions::new();
    open.access_mode(0x0100).custom_flags(0x0200_0000);
    let times = FileTimes::new().set_modified(then).set_created(then);
    open.open(path).unwrap().set_times(times).unwrap();
}

fn git(project: &Path) {
    for args in [&["init", "-q"][..], &["add", "-A"]] {
        let done = Command::new("git")
            .arg("-C")
            .arg(project)
            .args(args)
            .output();
        assert!(done.unwrap().status.success());
    }
}

fn measure(what: &str, packages: &Path, places: &Places) -> f64 {
    let mut all: Vec<f64> = (0..TIMES)
        .map(|_| {
            let started = Instant::now();
            let seen = preview(packages, places).unwrap();
            assert!(seen.item.kept.is_empty(), "{:?}", seen.item.kept);
            started.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    let each: Vec<String> = all.iter().map(|ms| format!("{ms:.1}")).collect();
    all.sort_by(f64::total_cmp);
    let middle = (all[TIMES / 2 - 1] + all[TIMES / 2]) / 2.0;
    println!("{what:<26} median {middle:6.1} ms of {}", each.join(", "));
    middle
}

fn main() {
    let name = format!("diskpier-bench-{}", process::id());
    let home = Home(env::temp_dir().join(name));
    fs::create_dir(&home.0).unwrap();
    let real = fs::canonicalize(&home.0).unwrap();
    let real = PathBuf::from(real.to_str().unwrap().trim_start_matches(r"\\?\"));
    let all = real.join("Projects");
    let site = all.join("site");

    let mut lock = String::from(r#"{"lockfileVersion":3,"packages":{"":{}"#);
    for p in 0..PACKAGES {
        let about = format!(r#"{{"name":"package-{p}","version":"1.0.0"}}"#);
        let folder = site.join("node_modules").join(format!("package-{p}"));
        put(&folder.join("package.json"), about.as_bytes());
        for f in 0..FILES {
            put(&folder.join(format!(r"lib\{f}.js")), &[b'x'; 2000]);
        }
        lock += &format!(r#","node_modules/package-{p}":{{"version":"1.0.0"}}"#);
    }
    put(&site.join("package-lock.json"), (lock + "}}").as_bytes());
    put(&site.join("package.json"), b"{}");
    put(&site.join(".gitignore"), b"node_modules\n.next\n");
    // All of them are in one Git project, as in many companies.
    git(&site);
    age(&site.join("node_modules"));

    let places = Places {
        local: real.join("Local"),
        roaming: real.join("Roaming"),
        system: Vec::new(),
        synced: Vec::new(),
        home: real.clone(),
    };
    let packages = site.join("node_modules");
    println!(
        "{PACKAGES} packages, {} files, {TIMES} times each",
        PACKAGES * (FILES + 1)
    );
    let alone = measure("A  alone", &packages, &places);
    for n in 0..10 {
        let other = site.join("sites").join(format!("other-{n}"));
        put(&other.join("package.json"), b"{}");
        put(&other.join(r".next\cache\bundle.js"), &vec![7u8; 2_000_000]);
        put(&other.join(r".next\BUILD_ID"), b"x");
    }
    git(&site);
    age(&site.join("sites"));
    let beside = measure("B  with ten more websites", &packages, &places);
    fs::remove_dir_all(site.join("sites")).unwrap();
    git(&site);
    let again = measure("C  after removing them", &packages, &places);
    println!(
        "B is {:.2} times A, and C {:.2}",
        beside / alone,
        again / alone
    );
}

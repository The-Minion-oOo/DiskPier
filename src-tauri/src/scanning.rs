//! Runs a scan in a process of its own: this same program, started with `--scan`.
//! It ends by itself when the window that started it is gone.

use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitCode, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use diskpier_core::{Control, Places, history, local_offset, report, scan, space};

use crate::{results::Results, settings::Settings};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FLAG: &str = "--scan";
/// What the scan prints once it starts working out labels.
const LABELS: &str = "labels";

/// DiskPier's own folder. Nothing else is ever written. It isn't named `DiskPier`,
/// because that is where the installer puts the program.
pub fn data() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?).join("DiskPierData"))
}

/// The drive Windows is on.
pub fn system_drive() -> char {
    let letter = env::var("SystemDrive").ok().and_then(|d| d.chars().next());
    letter
        .filter(char::is_ascii_alphabetic)
        .unwrap_or('C')
        .to_ascii_uppercase()
}

pub fn results_file(data: &Path, drive: char) -> PathBuf {
    data.join(format!("last-scan-{drive}.json"))
}

/// Does the work if this process was started for it.
pub fn child() -> Option<ExitCode> {
    if env::args().nth(1)? != FLAG {
        return None;
    }
    // The window holds the other end of this. It closes to stop the scan, and Windows
    // closes it if the window crashes.
    thread::spawn(|| {
        let _ = io::stdin().read_to_end(&mut Vec::new());
        std::process::exit(2);
    });
    let drive = env::args().nth(2).and_then(|d| d.chars().next());
    let drive = drive.filter(char::is_ascii_uppercase);
    Some(match drive.map_or(Err("Which drive?".into()), work) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    })
}

fn say(line: &str) {
    // If nobody listens any more, the thread above ends this process.
    let _ = writeln!(io::stdout(), "{line}");
}

fn work(drive: char) -> Result<(), String> {
    let begun = Instant::now();
    let places = Places::from_env().ok_or("Couldn't find your user folder.")?;
    let data = data().ok_or("Couldn't find your user folder.")?;
    let root = PathBuf::from(format!("{drive}:\\"));
    let control = Arc::new(Control::default());
    let watched = Arc::clone(&control);
    let watch = thread::spawn(move || {
        while Arc::strong_count(&watched) > 1 {
            say(&watched.progress().to_string());
            thread::sleep(Duration::from_millis(200));
        }
    });
    let found = scan(&root, &control).map_err(|e| format!("Couldn't scan {drive}: {e}"))?;
    drop(control);
    let _ = watch.join();
    say(LABELS);
    let report = report(&found, &places);
    let (folder, volume) = (data.join("history"), history::volume(drive, &found));
    let days = Settings::load(&data).days;
    let periods = history::periods(&found, &report, &folder, &volume, days);
    let space = space(&root).map_err(|e| format!("Couldn't measure {drive}: {e}"))?;
    let mut results = Results::new(drive, &found, &report, (periods, days), space);
    let snapshot = history::Snapshot::new(&found, &report);
    keep(&folder, &volume, &snapshot, || {
        results.took(begun.elapsed());
        results.save(&results_file(&data, drive))
    })
    .map_err(|e| format!("Couldn't save the results: {e}"))
}

/// Saves a scan for later scans to compare with, and for the window. Old ones only go
/// once both worked.
fn keep(
    folder: &Path,
    volume: &str,
    snapshot: &history::Snapshot,
    results: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let file = history::save(folder, volume, snapshot)?;
    if let Err(e) = results() {
        // Nobody will see this scan, so nothing should be compared with it.
        let _ = fs::remove_file(file);
        return Err(e);
    }
    history::prune(folder, volume, snapshot.at, local_offset());
    Ok(())
}

/// Lets go of a running scan's input, which ends it.
#[derive(Default)]
pub struct Running(Mutex<Option<ChildStdin>>);

impl Running {
    pub fn stop(&self) {
        *self.0.lock().unwrap() = None;
    }

    pub fn start(&self, drive: char) -> Result<Child, String> {
        let failed = |e: io::Error| format!("Couldn't start the scan: {e}");
        let mut running = self.0.lock().unwrap();
        if running.is_some() {
            return Err("A scan is already running.".into());
        }
        let program = env::current_exe().map_err(failed)?;
        let mut process = Command::new(&program)
            // Not the folder DiskPier was started in, which may be anyone's.
            .current_dir(program.parent().unwrap_or(&program))
            .args([FLAG, &drive.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        *running = process.stdin.take();
        Ok(process)
    }

    /// Waits for a scan to end. `Ok(false)` means it was stopped. `progress` gets the
    /// number of folders read, or `None` once the labels are being worked out.
    pub fn follow(
        &self,
        mut process: Child,
        progress: impl Fn(Option<u64>),
    ) -> Result<bool, String> {
        if let Some(out) = process.stdout.take() {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                match line.parse() {
                    Ok(folders) => progress(Some(folders)),
                    Err(_) if line == LABELS => progress(None),
                    Err(_) => {}
                }
            }
        }
        let mut problem = String::new();
        if let Some(mut e) = process.stderr.take() {
            let _ = e.read_to_string(&mut problem);
        }
        let ended = process.wait();
        let stopped = self.0.lock().unwrap().take().is_none();
        match ended {
            Ok(s) if s.success() => Ok(true),
            _ if stopped => Ok(false),
            _ if problem.trim().is_empty() => Err("The scan ended unexpectedly.".into()),
            _ => Err(problem.trim().to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_scan_that_cannot_be_saved_leaves_the_last_one() {
        let top = env::temp_dir().join(format!("diskpier-keep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let (folder, file) = (top.join("history"), top.join("last-scan-X.json"));
        let now = crate::now();
        // One old enough to be pruned, if the third scan worked.
        let scan = |at| history::Snapshot {
            at,
            folders: vec![(0, "x".into(), 5)],
        };
        let results = |text: &'static str| {
            let file = file.clone();
            let write = move |out: &mut dyn Write| out.write_all(text.as_bytes());
            move || diskpier_core::save::save(&file, &file.with_extension("tmp"), write)
        };
        let old = now - 300 * 86_400;
        keep(&folder, "X-1", &scan(old), results("old")).unwrap();
        keep(&folder, "X-1", &scan(now - 9), results("first")).unwrap();

        // Something has the file open, so it can't be replaced.
        let open = fs::File::options().read(true).share_mode(1).open(&file);
        assert!(keep(&folder, "X-1", &scan(now), results("second")).is_err());
        drop(open.unwrap());
        assert_eq!(history::times(&folder, "X-1"), [old, now - 9]);
        assert_eq!(fs::read(&file).unwrap(), b"first");

        // After a restart it works as if nothing had happened.
        keep(&folder, "X-1", &scan(now), results("third")).unwrap();
        assert_eq!(history::times(&folder, "X-1"), [now - 9, now]);
        assert_eq!(fs::read(&file).unwrap(), b"third");
        let names = |f: &Path| fs::read_dir(f).unwrap().count();
        assert_eq!((names(&folder), names(&top)), (2, 2), "drafts are left");
        fs::remove_dir_all(top).unwrap();
    }
}

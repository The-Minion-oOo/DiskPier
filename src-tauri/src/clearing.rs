//! Clearing, as the window sees it. The page can only name things by their number in
//! the last scan. They are checked first, and only what passed can then be cleared,
//! once. `diskpier-clean` checks each of them again right before it touches it.

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use diskpier_clean::{Preview, Skip, Store, Unfinished, is_administrator, preview};
use diskpier_core::Places;
use serde::{Deserialize, Serialize};

/// Set while testing, so that only made-up projects can be cleared.
const PRACTICE: &str = "DISKPIER_PRACTICE";
const LOG: &str = "cleared.jsonl";

pub struct Clearing {
    store: Mutex<Result<Store, String>>,
    checked: Mutex<Option<Checked>>,
    left: Mutex<Vec<Unfinished>>,
    lost: Mutex<Vec<PathBuf>>,
    stop: AtomicBool,
    /// DiskPier is about to end, so no more folders are begun.
    ended: AtomicBool,
    /// Only made-up projects can be cleared.
    pub practice: bool,
    /// Whether files are being moved or deleted right now. `main` sets it.
    pub running: AtomicBool,
}

struct Checked {
    token: u64,
    /// The scan that the numbers in `found` belong to.
    at: i64,
    found: Vec<(usize, Preview)>,
}

/// One thing, after checking or clearing it.
#[derive(Serialize)]
pub struct Outcome {
    pub id: usize,
    pub size: u64,
    /// Bytes other folders use too, so they don't come back.
    shared: u64,
    kept: Vec<(String, u64)>,
    /// Why it was left alone.
    pub problem: Option<String>,
    /// It stopped partway, so there is something to settle.
    unfinished: bool,
}

#[derive(Serialize)]
pub struct Plan {
    token: u64,
    found: Vec<Outcome>,
}

#[derive(Serialize)]
pub struct Left {
    jobs: Vec<LeftJob>,
    lost: Vec<PathBuf>,
}

#[derive(Serialize)]
struct LeftJob {
    path: PathBuf,
    deleting: bool,
}

/// One line of the clearing history.
#[derive(Serialize, Deserialize)]
pub struct Entry {
    at: u64,
    bytes: u64,
    places: usize,
}

fn failed(id: usize, e: &Skip) -> Outcome {
    Outcome {
        id,
        size: 0,
        shared: 0,
        kept: Vec::new(),
        problem: Some(e.to_string()),
        unfinished: matches!(e, Skip::Unfinished(_)),
    }
}

fn places() -> Result<Places, String> {
    Places::from_env().ok_or_else(|| "Couldn't find your user folder.".into())
}

impl Clearing {
    pub fn new(data: &Path) -> Self {
        let folder = data.join("clearing");
        let practice = env::var_os(PRACTICE).is_some();
        let store = if is_administrator() {
            // Programs with fewer rights could then steer what is moved and deleted.
            Err(
                "DiskPier doesn't clear anything as administrator. Quit it and start it normally."
                    .into(),
            )
        } else if practice {
            Store::practice(folder).map_err(|e| format!("Clearing isn't available: {e}."))
        } else {
            Store::new(folder).map_err(|e| format!("Clearing isn't available: {e}."))
        };
        Self {
            store: Mutex::new(store),
            checked: Mutex::new(None),
            left: Mutex::new(Vec::new()),
            lost: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            practice,
            running: AtomicBool::new(false),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }

    pub fn end(&self) {
        self.ended.store(true, Relaxed);
        self.stop();
    }

    pub fn has_ended(&self) -> bool {
        self.ended.load(Relaxed)
    }

    /// Looks at each folder as it is now and changes nothing. `None` if stopped.
    pub fn check(
        &self,
        at: i64,
        wanted: Vec<(usize, PathBuf)>,
        progress: impl Fn(usize) + Sync,
    ) -> Result<Option<Plan>, String> {
        *self.checked.lock().unwrap() = None;
        self.store.lock().unwrap().as_ref().map_err(String::clone)?;
        self.stop.store(false, Relaxed);
        let places = places()?;
        // Each check opens thousands of files, so this leaves half the PC for others.
        let at_once = thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8));
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let results = Mutex::new(Vec::new());
        thread::scope(|s| {
            for _ in 0..at_once {
                s.spawn(|| {
                    while let Some((id, path)) = wanted.get(next.fetch_add(1, Relaxed)) {
                        if self.stop.load(Relaxed) {
                            return;
                        }
                        let seen = preview(path, &places);
                        results.lock().unwrap().push((*id, seen));
                        progress(done.fetch_add(1, Relaxed) + 1);
                    }
                });
            }
        });
        if self.stop.load(Relaxed) {
            return Ok(None);
        }
        let (mut found, mut told) = (Vec::new(), Vec::new());
        for (id, seen) in results.into_inner().unwrap() {
            match seen {
                Ok(seen) => {
                    let i = &seen.item;
                    let inside =
                        |p: &Path| p.strip_prefix(&i.path).unwrap_or(p).display().to_string();
                    told.push(Outcome {
                        id,
                        size: i.bytes,
                        shared: seen.shared,
                        kept: i.kept.iter().map(|k| (inside(&k.path), k.bytes)).collect(),
                        problem: None,
                        unfinished: false,
                    });
                    found.push((id, seen));
                }
                Err(e) => told.push(failed(id, &e)),
            }
        }
        // Biggest first, like every other list.
        found.sort_by_key(|(_, seen)| std::cmp::Reverse(seen.item.bytes));
        told.sort_by_key(|o| std::cmp::Reverse(o.size));
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        // JavaScript keeps whole numbers up to 2^53, and microseconds fit in that.
        let token = since.unwrap_or_default().as_micros() as u64;
        *self.checked.lock().unwrap() = Some(Checked { token, at, found });
        Ok(Some(Plan { token, found: told }))
    }

    /// Clears what the last check approved. It can be used only once. Also returns which
    /// scan the numbers belong to.
    pub fn clear(
        &self,
        token: u64,
        progress: impl Fn(usize),
    ) -> Result<(i64, Vec<Outcome>), String> {
        let mut store = self.store.lock().unwrap();
        let store = store.as_mut().map_err(|e| e.clone())?;
        let checked = self.checked.lock().unwrap().take();
        let checked = checked
            .filter(|c| c.token == token)
            .ok_or("That preview is no longer valid. Make a new one.")?;
        let places = places()?;
        self.stop.store(false, Relaxed);
        let mut out = Vec::new();
        for (n, (id, seen)) in checked.found.into_iter().enumerate() {
            if self.stop.load(Relaxed) || self.has_ended() {
                break;
            }
            progress(n);
            out.push(match store.clear(&seen, &places) {
                Ok(done) => {
                    let kept = done
                        .kept
                        .iter()
                        .map(|k| (k.display().to_string(), 0))
                        .collect();
                    Outcome {
                        id,
                        size: seen.item.bytes,
                        shared: 0,
                        kept,
                        problem: None,
                        unfinished: false,
                    }
                }
                Err(e) => failed(id, &e),
            });
        }
        Ok((checked.at, out))
    }

    /// What an earlier clearing left half done.
    pub fn leftovers(&self) -> Result<Left, String> {
        let mut store = self.store.lock().unwrap();
        let store = store.as_mut().map_err(|e| e.clone())?;
        let found = store.leftovers().map_err(|e| e.to_string())?;
        let jobs = found.jobs.iter().map(|j| LeftJob {
            path: j.path.clone(),
            deleting: j.deleting,
        });
        *self.lost.lock().unwrap() = found.lost.clone();
        let left = Left {
            jobs: jobs.collect(),
            lost: found.lost,
        };
        *self.left.lock().unwrap() = found.jobs;
        Ok(left)
    }

    /// A folder without a note, by its place in that list.
    pub fn lost(&self, n: usize) -> Option<PathBuf> {
        self.lost.lock().unwrap().get(n).cloned()
    }

    /// Finishes everything on that list, or puts back what still can be.
    pub fn settle(&self, undo: bool) -> Result<(), String> {
        let mut store = self.store.lock().unwrap();
        let store = store.as_mut().map_err(|e| e.clone())?;
        for job in std::mem::take(&mut *self.left.lock().unwrap()) {
            let path = job.path.display().to_string();
            let done = if undo && !job.deleting {
                store.put_back(&job)
            } else if undo {
                Ok(())
            } else {
                store.finish(job).map(drop)
            };
            done.map_err(|e| format!("{path}: {e}"))?;
        }
        Ok(())
    }
}

pub fn remember(data: &Path, bytes: u64, places: usize) -> io::Result<()> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let at = since.unwrap_or_default().as_secs();
    let line = serde_json::to_string(&Entry { at, bytes, places })?;
    let mut file = fs::File::options()
        .create(true)
        .append(true)
        .open(data.join(LOG))?;
    writeln!(file, "{line}")
}

/// Newest first. Lines that can't be read are passed over.
pub fn log(data: &Path) -> Vec<Entry> {
    let text = fs::read_to_string(data.join(LOG)).unwrap_or_default();
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

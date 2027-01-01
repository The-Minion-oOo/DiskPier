//! Clearing, as the window sees it. The page can only name things by their number in
//! the last scan. They are checked first, and only what passed can then be cleared,
//! once. `diskpier-clean` checks each of them again right before it touches it.

use std::{
    env,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    thread,
};

use diskpier_clean::{
    Cleared, Entry, Preview, Progress, Session, Skip, Store, Unfinished, history, together,
};
use diskpier_core::{Control, Places};
use serde::Serialize;

/// Set while testing, so that only made-up projects can be cleared.
const PRACTICE: &str = "DISKPIER_PRACTICE";

pub struct Clearing {
    folder: PathBuf,
    store: Mutex<Result<Store, String>>,
    now: Mutex<Now>,
    tokens: AtomicU64,
    left: Mutex<Vec<Unfinished>>,
    lost: Mutex<Vec<PathBuf>>,
    /// DiskPier is about to end, so no more folders are begun.
    ended: AtomicBool,
    /// Only made-up projects can be cleared.
    pub practice: bool,
    /// Whether files are being moved or deleted right now. `main` sets it.
    pub running: AtomicBool,
}

/// What the page is busy with. It numbers its dialogs, so a word about one that is closed
/// can't come too late and hit the next one.
#[derive(Default)]
struct Now {
    /// The dialog that somebody is reading: a preview, or how a clearing went.
    dialog: Option<u64>,
    checked: Option<Checked>,
    /// Stops what is going on for a dialog.
    controls: Vec<(u64, Weak<Control>)>,
}

impl Now {
    fn stop(&self, only: Option<u64>) {
        for (dialog, control) in &self.controls {
            if only.is_none_or(|o| *dialog <= o)
                && let Some(control) = control.upgrade()
            {
                control.stop();
            }
        }
    }
}

struct Checked {
    token: u64,
    /// The scan that the numbers in `found` belong to.
    at: i64,
    found: Vec<(usize, Preview)>,
}

/// One thing after checking it.
#[derive(Serialize)]
pub struct Look {
    id: usize,
    /// The space that should come back.
    bytes: u64,
    /// Everything in it that stays, with its size.
    kept: Vec<(String, u64)>,
    /// Why it will be left alone.
    problem: Option<String>,
}

#[derive(Serialize)]
pub struct Plan {
    token: u64,
    found: Vec<Look>,
    /// For all of them together, because they can share files.
    bytes: u64,
    /// Files that are used elsewhere too, so their space doesn't come back.
    shared: u64,
}

/// One thing after clearing it, or after trying to.
#[derive(Serialize)]
pub struct Outcome {
    pub id: usize,
    /// The space that its deleted files took, counted right before they were deleted.
    pub bytes: u64,
    /// How many things of the person's own stayed.
    kept: usize,
    /// Only for a download cache of which some parts went and some didn't.
    parts: Vec<Part>,
    /// Why it was left alone, or why it stopped.
    pub problem: Option<String>,
    /// It stopped partway, so there is something to settle.
    unfinished: bool,
}

#[derive(Serialize)]
struct Part {
    name: String,
    bytes: u64,
    went: Went,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Went {
    Yes,
    No,
    /// It was moved aside, so there is something to settle.
    Partly,
}

#[derive(Serialize)]
pub struct Left {
    jobs: Vec<LeftJob>,
    lost: Vec<PathBuf>,
}

impl Left {
    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty() && self.lost.is_empty()
    }
}

#[derive(Serialize)]
struct LeftJob {
    path: PathBuf,
    deleting: bool,
}

fn outcome(id: usize, path: &Path, done: Result<Cleared, Skip>) -> Outcome {
    let inside = |p: &Path| p.strip_prefix(path).unwrap_or(p).display().to_string();
    let stopped = |e: &Skip| matches!(e, Skip::Unfinished(_));
    match done {
        Ok(done) => Outcome {
            id,
            bytes: done.bytes,
            kept: done.kept.len(),
            parts: match done.problem {
                None => Vec::new(),
                Some(ref e) => (done.sections.iter())
                    .map(|s| Part {
                        name: inside(&s.path),
                        bytes: s.bytes,
                        went: match s.progress {
                            Progress::Cleared => Went::Yes,
                            Progress::Stopped if stopped(e) => Went::Partly,
                            Progress::Stopped | Progress::Untouched => Went::No,
                        },
                    })
                    .collect(),
            },
            unfinished: done.problem.as_ref().is_some_and(stopped),
            problem: done.problem.map(|e| e.to_string()),
        },
        Err(e) => Outcome {
            id,
            bytes: 0,
            kept: 0,
            parts: Vec::new(),
            problem: Some(e.to_string()),
            unfinished: stopped(&e),
        },
    }
}

fn places() -> Result<Places, String> {
    Places::from_env().ok_or_else(|| "Couldn't find your user folder.".into())
}

impl Clearing {
    pub fn new(data: &Path) -> Self {
        Self::with(data, env::var_os(PRACTICE).is_some())
    }

    pub fn with(data: &Path, practice: bool) -> Self {
        let folder = data.join("clearing");
        // The library refuses too many rights, and everything below goes through it.
        let store = match practice {
            true => Store::practice(folder.clone()),
            false => Store::new(folder.clone()),
        };
        let store = store.map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied if e.raw_os_error().is_none() => e.to_string(),
            _ => format!("Clearing isn't available: {e}."),
        });
        Self {
            folder,
            store: Mutex::new(store),
            now: Mutex::default(),
            tokens: AtomicU64::new(1),
            left: Mutex::new(Vec::new()),
            lost: Mutex::new(Vec::new()),
            ended: AtomicBool::new(false),
            practice,
            running: AtomicBool::new(false),
        }
    }

    /// For what `dialog` is about to do. Several folders are looked at together, so each
    /// gets only two threads to read with.
    pub fn control(&self, dialog: u64) -> Arc<Control> {
        let new = Arc::new(Control::with_threads(2));
        let mut now = self.now.lock().unwrap();
        now.controls.retain(|(_, c)| c.strong_count() > 0);
        now.controls.push((dialog, Arc::downgrade(&new)));
        new
    }

    /// Somebody reads `dialog` from now on, unless it was stopped already.
    pub fn show(&self, dialog: u64, control: &Control) {
        let mut now = self.now.lock().unwrap();
        if !control.is_stopped() {
            now.dialog = Some(dialog);
        }
    }

    /// Stops what `dialog` is doing.
    pub fn halt(&self, dialog: u64) {
        self.now.lock().unwrap().stop(Some(dialog));
    }

    /// Nobody is looking at `dialog` any more, or at one before it, so a preview in there
    /// can't be agreed to either.
    pub fn close(&self, dialog: u64) {
        let mut now = self.now.lock().unwrap();
        now.stop(Some(dialog));
        if now.dialog.is_some_and(|d| d <= dialog) {
            (now.dialog, now.checked) = (None, None);
        }
    }

    /// The page is gone, and all of its dialogs with it.
    pub fn stop(&self) {
        let mut now = self.now.lock().unwrap();
        now.stop(None);
        (now.dialog, now.checked) = (None, None);
    }

    /// After a crash in here, only a new start knows what is on the drive.
    fn store(&self) -> Result<MutexGuard<'_, Result<Store, String>>, String> {
        let store = self.store.lock();
        store.map_err(|_| "Something went wrong before. Quit DiskPier and open it again.".into())
    }

    pub fn end(&self) {
        self.ended.store(true, Relaxed);
        self.stop();
    }

    pub fn has_ended(&self) -> bool {
        self.ended.load(Relaxed)
    }

    /// Whether somebody is reading a preview, or how a clearing went.
    pub fn is_read(&self) -> bool {
        self.now.lock().unwrap().dialog.is_some()
    }

    /// Looks at each folder as it is now and changes nothing. `None` if stopped.
    pub fn check(
        &self,
        at: i64,
        wanted: Vec<(usize, PathBuf)>,
        control: &Control,
        progress: impl Fn(usize) + Sync,
    ) -> Result<Option<Plan>, String> {
        self.now.lock().unwrap().checked = None;
        self.store()?.as_ref().map_err(String::clone)?;
        let places = places()?;
        // What they have in common, such as the running programs, is found out once.
        let session = Session::new(&places, control);
        // Each check opens thousands of files, so this leaves half the PC for others.
        let at_once = thread::available_parallelism().map_or(2, |n| (n.get() / 4).clamp(1, 4));
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let results = Mutex::new(Vec::new());
        thread::scope(|s| {
            for _ in 0..at_once.min(wanted.len()) {
                s.spawn(|| {
                    while let Some((id, path)) = wanted.get(next.fetch_add(1, Relaxed)) {
                        if control.is_stopped() {
                            return;
                        }
                        let seen = session.preview(path);
                        results.lock().unwrap().push((*id, seen));
                        progress(done.fetch_add(1, Relaxed) + 1);
                    }
                });
            }
        });
        if control.is_stopped() {
            return Ok(None);
        }
        let (mut found, mut told) = (Vec::new(), Vec::new());
        for (id, seen) in results.into_inner().unwrap() {
            match seen {
                Ok(seen) => {
                    let i = &seen.item;
                    let inside =
                        |p: &Path| p.strip_prefix(&i.path).unwrap_or(p).display().to_string();
                    told.push(Look {
                        id,
                        bytes: i.bytes,
                        kept: i.kept.iter().map(|k| (inside(&k.path), k.bytes)).collect(),
                        problem: None,
                    });
                    found.push((id, seen));
                }
                Err(e) => told.push(Look {
                    id,
                    bytes: 0,
                    kept: Vec::new(),
                    problem: Some(e.to_string()),
                }),
            }
        }
        // Biggest first, like every other list.
        found.sort_by_key(|(_, seen)| std::cmp::Reverse(seen.item.bytes));
        told.sort_by_key(|o| std::cmp::Reverse(o.bytes));
        let (bytes, shared) = together(found.iter().map(|(_, seen)| seen));
        let token = self.tokens.fetch_add(1, Relaxed);
        let mut now = self.now.lock().unwrap();
        // Under the same lock that `stop` takes, so a closed window leaves no preview.
        if control.is_stopped() {
            return Ok(None);
        }
        now.checked = Some(Checked { token, at, found });
        Ok(Some(Plan {
            token,
            found: told,
            bytes,
            shared,
        }))
    }

    /// Takes what the last check approved. It can be used only once.
    fn approved(&self, token: u64) -> Option<Checked> {
        let mut now = self.now.lock().unwrap();
        now.checked.take_if(|c| c.token == token)
    }

    /// Clears what the last check approved. Also returns which scan the numbers belong to.
    pub fn clear(
        &self,
        token: u64,
        control: &Control,
        progress: impl Fn(usize),
    ) -> Result<(i64, Vec<Outcome>), String> {
        let mut store = self.store()?;
        let store = store.as_mut().map_err(|e| e.clone())?;
        let checked = self
            .approved(token)
            .ok_or("That preview is no longer valid. Make a new one.")?;
        let places = places()?;
        store.begin();
        let mut out = Vec::new();
        for (n, (id, seen)) in checked.found.into_iter().enumerate() {
            if control.is_stopped() || self.has_ended() {
                break;
            }
            progress(n);
            match store.clear(&seen, &places, control) {
                Err(Skip::Stopped) => break,
                done => out.push(outcome(id, &seen.item.path, done)),
            }
        }
        Ok((checked.at, out))
    }

    /// What an earlier clearing left half done.
    pub fn leftovers(&self) -> Result<Left, String> {
        let mut store = self.store()?;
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

    /// Finishes everything on that list, or puts back what still can be. One that fails
    /// doesn't keep the others waiting.
    pub fn settle(&self, undo: bool) -> Result<(), String> {
        let mut store = self.store()?;
        let store = store.as_mut().map_err(|e| e.clone())?;
        let mut problems = Vec::new();
        for job in std::mem::take(&mut *self.left.lock().unwrap()) {
            let path = job.path.display().to_string();
            let done = if undo && !job.deleting {
                store.put_back(&job)
            } else if undo {
                Ok(())
            } else {
                store.finish(job).map(drop)
            };
            if let Err(e) = done {
                problems.push(format!("{path}: {e}."));
            }
        }
        match problems.is_empty() {
            true => Ok(()),
            false => Err(problems.join(" ")),
        }
    }

    /// What was cleared so far, newest first.
    pub fn history(&self) -> Vec<Entry> {
        history(&self.folder, self.practice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_about_one_dialog_says_nothing_about_another() {
        let data = env::temp_dir().join(format!("diskpier-dialog-{}", std::process::id()));
        let c = Clearing::with(&data, true);
        let first = c.control(1);
        c.show(1, &first);
        assert!(c.is_read());
        // The second one begins before the page's goodbye to the first one arrives.
        let second = c.control(2);
        c.show(2, &second);
        c.close(1);
        assert!(first.is_stopped() && !second.is_stopped() && c.is_read());
        c.halt(2);
        assert!(
            second.is_stopped() && c.is_read(),
            "its result is still shown"
        );
        c.close(2);
        assert!(!c.is_read());
        // The next question found nothing to show, and the window closes with its number.
        let result = c.control(5);
        c.show(5, &result);
        c.close(6);
        assert!(!c.is_read());
        // Closed before it even began to show something.
        let third = c.control(7);
        c.close(7);
        c.show(7, &third);
        assert!(third.is_stopped() && !c.is_read());
        // A page that is loaded again knows none of them.
        let fourth = c.control(8);
        c.show(8, &fourth);
        c.stop();
        assert!(fourth.is_stopped() && !c.is_read());
        drop(std::fs::remove_dir_all(data));
    }
}

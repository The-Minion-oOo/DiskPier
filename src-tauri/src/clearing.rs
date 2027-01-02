//! Clearing, as the window sees it. The page can only name things by their number in
//! the last scan. They are checked first, and only what passed can then be cleared,
//! once. `diskpier-clean` checks each of them again right before it touches it.

use std::{
    env, io,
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

use crate::results::Results;

/// Set while testing, so that only made-up projects can be cleared.
const PRACTICE: &str = "DISKPIER_PRACTICE";

pub struct Clearing {
    folder: PathBuf,
    store: Mutex<Result<Store, String>>,
    now: Mutex<Now>,
    tokens: AtomicU64,
    left: Mutex<Vec<Unfinished>>,
    /// Where those folders are now, in the same order.
    held: Mutex<Vec<PathBuf>>,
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
    /// The space that should come back: that of each file of which the last name was deleted.
    bytes: u64,
    /// The space of deleted files that are used elsewhere too, so it stays in use. Each file
    /// counts for one folder only.
    shared: u64,
    /// For the last scan: the bytes that went from the folder, if that isn't all of it.
    #[serde(skip)]
    some: Option<u64>,
    /// Its number for [`Store::end`].
    #[serde(skip)]
    place: Option<u32>,
    /// How many things of the person's own stayed.
    kept: usize,
    /// Only for a download cache of which some parts went and some didn't.
    parts: Vec<Part>,
    /// Why it was left alone, or why it stopped.
    problem: Option<String>,
    /// It stopped partway, so there is something to settle.
    unfinished: bool,
}

impl Outcome {
    /// For the last scan, if anything went: the bytes, or `None` if all of it did.
    fn gone(&self) -> Option<(usize, Option<u64>)> {
        let some = self.parts.iter().any(|p| matches!(p.went, Went::Yes));
        (self.problem.is_none() || some).then_some((self.id, self.some))
    }
}

/// Takes what was cleared off the last scan and saves that. If it can't be saved, this says
/// why. The file is stale then, and nobody reads it again.
pub fn take_off(
    outcomes: &[Outcome],
    results: &mut Results,
    free: u64,
    save: impl FnOnce(&Results) -> io::Result<()>,
) -> Option<String> {
    let gone: Vec<_> = outcomes.iter().filter_map(Outcome::gone).collect();
    results.cleared(&gone, free);
    // Nobody knows yet how much of these is left, so the file stays stale until the next scan.
    if outcomes.iter().any(|o| o.unfinished) {
        return None;
    }
    save(results).err().map(|e| e.to_string())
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
    /// Some of it is gone.
    deleting: bool,
    /// Whether DiskPier still knows what may be deleted.
    finish: bool,
}

fn outcome(id: usize, path: &Path, done: Result<Cleared, Skip>) -> Outcome {
    let inside = |p: &Path| p.strip_prefix(path).unwrap_or(p).display().to_string();
    let stopped = |e: &Skip| matches!(e, Skip::Unfinished(_));
    match done {
        Ok(done) => Outcome {
            id,
            bytes: done.bytes,
            shared: done.shared,
            some: (done.problem.is_some() || done.left > 0).then_some(done.bytes + done.shared),
            place: Some(done.place),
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
            shared: 0,
            some: None,
            place: None,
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
            io::ErrorKind::PermissionDenied if e.raw_os_error().is_none() => e.to_string(),
            _ => format!("Clearing isn't available: {e}."),
        });
        Self {
            folder,
            store: Mutex::new(store),
            now: Mutex::default(),
            tokens: AtomicU64::new(1),
            left: Mutex::default(),
            held: Mutex::default(),
            lost: Mutex::default(),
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
        let mut out: Vec<Outcome> = Vec::new();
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
        // A later folder can have had the last name of a file from an earlier one.
        let shared = store.end();
        for o in &mut out {
            o.shared = o.place.and_then(|p| shared.get(&p)).copied().unwrap_or(0);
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
            finish: j.can_finish(),
        });
        *self.held.lock().unwrap() = found.jobs.iter().map(|j| store.held(j)).collect();
        *self.lost.lock().unwrap() = found.lost.clone();
        let left = Left {
            jobs: jobs.collect(),
            lost: found.lost,
        };
        *self.left.lock().unwrap() = found.jobs;
        Ok(left)
    }

    /// Where an interrupted one is now, by its place in that list.
    pub fn held(&self, n: usize) -> Option<PathBuf> {
        self.held.lock().unwrap().get(n).cloned()
    }

    /// A folder without a note, by its place in that list.
    pub fn lost(&self, n: usize) -> Option<PathBuf> {
        self.lost.lock().unwrap().get(n).cloned()
    }

    /// Finishes what it can on that list, or puts back what it can. One that fails doesn't
    /// keep the others waiting. Returns everything that stayed.
    pub fn settle(&self, undo: bool) -> Result<Vec<PathBuf>, String> {
        let mut store = self.store()?;
        let store = store.as_mut().map_err(|e| e.clone())?;
        let (mut kept, mut problems) = (Vec::new(), Vec::new());
        for job in std::mem::take(&mut *self.left.lock().unwrap()) {
            let path = job.path.display().to_string();
            let done = match (undo, job.deleting, job.can_finish()) {
                (true, false, _) => store.put_back(&job),
                (true, true, false) => store.put_back_rest(&job),
                (false, _, true) => store.finish(job).map(|stayed| kept.extend(stayed)),
                // It waits for the other button.
                _ => Ok(()),
            };
            if let Err(e) = done {
                problems.push(format!("{path}: {e}."));
            }
        }
        match problems.is_empty() {
            true => Ok(kept),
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
    use crate::results::tests::sample;
    use diskpier_clean::Section;

    /// A cache with two parts. The first one went, and the second one is `how`.
    fn partly(path: &Path, (bytes, shared): (u64, u64), how: Progress, e: Skip) -> Cleared {
        let section = |name, progress| Section {
            path: path.join(name),
            progress,
            bytes: 7,
        };
        Cleared {
            bytes,
            shared,
            left: 0,
            place: 1,
            size: bytes + shared,
            gained: 0,
            kept: Vec::new(),
            sections: vec![section("a", Progress::Cleared), section("b", how)],
            problem: Some(e),
        }
    }

    /// The lists go by what was deleted, even if none of the space comes back.
    #[test]
    fn what_was_cleared_leaves_the_last_scan() {
        let (top, whole) = sample("taken-off");
        let file = top.join("last-scan-X.json");
        whole.save(&file).unwrap();
        let fresh = || Results::load(&file).unwrap();
        let id = (0..).find(|id| fresh().clearable(*id).is_some()).unwrap();
        let path = fresh().clearable(id).unwrap();
        let ready = whole.summary.ready;
        let open = || Skip::Unfinished(io::Error::other("trouble"));
        let none = Cleared {
            sections: Vec::new(),
            problem: None,
            ..partly(&path, (0, 900), Progress::Cleared, Skip::Open)
        };
        // What happened, how much can still be cleared, and whether that is certain.
        for (done, left, certain) in [
            (Ok(none), 0, true),
            (Err(Skip::Open), ready, true),
            (Err(open()), ready, false),
            (
                Ok(partly(&path, (0, 900), Progress::Stopped, Skip::Open)),
                ready - 900,
                true,
            ),
            (
                Ok(partly(&path, (500, 0), Progress::Stopped, Skip::Open)),
                ready - 500,
                true,
            ),
            (
                Ok(partly(&path, (500, 900), Progress::Stopped, open())),
                ready - 1400,
                false,
            ),
        ] {
            let about = format!("{done:?}");
            let out = [outcome(id, &path, done)];
            assert_eq!(out[0].unfinished, !certain, "{about}");
            let mut results = fresh();
            Results::doubt(&file).unwrap();
            assert_eq!(take_off(&out, &mut results, 5, |r| r.save(&file)), None);
            assert_eq!(results.summary.ready, left, "{about}");
            // The next start shows the same, or scans first.
            let next = Results::load(&file);
            assert_eq!(next.is_some(), certain, "{about}");
            if let Some(next) = next {
                assert_eq!(
                    (next.summary.ready, next.summary.free),
                    (left, 5),
                    "{about}"
                );
            }
            whole.save(&file).unwrap();
        }
        std::fs::remove_dir_all(top).unwrap();
    }

    /// Something changed at the last moment, so it stayed and can still be cleared.
    #[test]
    fn what_stayed_is_still_on_the_lists() {
        let (top, whole) = sample("stayed");
        let file = top.join("last-scan-X.json");
        whole.save(&file).unwrap();
        let id = (0..).find(|id| whole.clearable(*id).is_some()).unwrap();
        let path = whole.clearable(id).unwrap();
        let (ready, gone) = (whole.summary.ready, 700);
        for (left, want) in [(0, 0), (ready - gone, ready - gone)] {
            let done = Cleared {
                left,
                problem: None,
                ..partly(&path, (500, 200), Progress::Cleared, Skip::Open)
            };
            let out = [outcome(id, &path, Ok(done))];
            let mut results = Results::load(&file).unwrap();
            let none = take_off(&out, &mut results, 5, |r| r.save(&file));
            assert_eq!(none, None);
            let next = Results::load(&file).unwrap();
            assert_eq!(next.summary.ready, want);
            assert_eq!(next.clearable(id).is_some(), left > 0);
            whole.save(&file).unwrap();
        }
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_failed_save_is_told_and_the_clearing_still_counts() {
        let (top, whole) = sample("unsaved");
        let file = top.join("last-scan-X.json");
        whole.save(&file).unwrap();
        let old = std::fs::read(&file).unwrap();
        let id = (0..).find(|id| whole.clearable(*id).is_some()).unwrap();
        let path = whole.clearable(id).unwrap();
        let some = || partly(&path, (500, 0), Progress::Untouched, Skip::Open);
        let all = Cleared {
            problem: None,
            ..some()
        };
        for done in [all, some()] {
            let mut results = Results::load(&file).unwrap();
            let before = results.summary.ready;
            let out = [outcome(id, &path, Ok(done))];
            Results::doubt(&file).unwrap();
            let full = |_: &Results| Err(io::ErrorKind::StorageFull.into());
            let why = take_off(&out, &mut results, 5, full);
            assert!(why.is_some(), "nobody is told");
            assert!(out[0].gone().is_some(), "the clearing itself counts");
            assert!(results.summary.ready < before);
            assert_eq!(std::fs::read(&file).unwrap(), old);
            assert!(
                Results::load(&file).is_none(),
                "old numbers after a restart"
            );
            whole.save(&file).unwrap();
        }
        std::fs::remove_dir_all(top).unwrap();
    }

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

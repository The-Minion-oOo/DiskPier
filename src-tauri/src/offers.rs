//! What is known about a newer version, and the one download that can run. Everything
//! here happens under one lock, so the order in which answers and clicks arrive can't
//! matter. The page only shows it.

use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;

/// `T` is what it takes to download a version. Tests use something simpler.
pub struct Offers<T>(Mutex<State<T>>);

struct State<T> {
    /// Goes up with each change, so the page can tell which view is the newest.
    revision: u64,
    /// The open window. Each one that is made gets a new number.
    window: Option<u64>,
    windows: u64,
    /// Checks are numbered when they start. An older answer never replaces a newer one.
    checks: u64,
    answered: u64,
    /// The checks that are still waiting: one nobody asked for, and one somebody did.
    waiting: [bool; 2],
    offers: u64,
    offer: Option<Offer<T>>,
    jobs: u64,
    job: Option<Running>,
    /// DiskPier is about to end.
    ended: bool,
}

struct Offer<T> {
    id: u64,
    version: String,
    what: T,
}

struct Running {
    id: u64,
    version: String,
    stage: Stage,
    percent: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Downloading,
    /// It waits for a clearing or a preview to be over.
    Waiting,
    Starting,
}

/// What the page shows.
#[derive(Serialize, Debug, PartialEq)]
pub struct View {
    revision: u64,
    offer: Option<OfferView>,
    job: Option<JobView>,
}

#[derive(Serialize, Debug, PartialEq)]
struct OfferView {
    id: u64,
    version: String,
}

#[derive(Serialize, Debug, PartialEq)]
struct JobView {
    version: String,
    stage: Stage,
    percent: Option<u8>,
}

pub const CLOSED: &str = "The update was stopped.";

impl<T> Default for Offers<T> {
    fn default() -> Self {
        Self(Mutex::new(State {
            revision: 0,
            window: None,
            windows: 0,
            checks: 0,
            answered: 0,
            waiting: [false; 2],
            offers: 0,
            offer: None,
            jobs: 0,
            job: None,
            ended: false,
        }))
    }
}

impl<T: Clone> Offers<T> {
    fn state(&self) -> MutexGuard<'_, State<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A window is being made. What an earlier one agreed to ends here.
    pub fn open(&self) -> u64 {
        let mut s = self.state();
        s.windows += 1;
        s.window = Some(s.windows);
        s.job = None;
        s.revision += 1;
        s.windows
    }

    /// The window is gone, and so is its permission to install anything. `false` if there
    /// is a later one, which keeps its own.
    pub fn close(&self, window: u64) -> bool {
        let mut s = self.state();
        if s.window != Some(window) {
            return false;
        }
        (s.window, s.job) = (None, None);
        s.revision += 1;
        true
    }

    /// DiskPier is about to end, so nothing can start any more.
    pub fn end(&self) {
        let mut s = self.state();
        (s.window, s.job, s.ended) = (None, None, true);
        s.revision += 1;
    }

    pub fn window(&self) -> Option<u64> {
        self.state().window
    }

    pub fn view(&self) -> View {
        let s = self.state();
        View {
            revision: s.revision,
            offer: s.offer.as_ref().map(|o| OfferView {
                id: o.id,
                version: o.version.clone(),
            }),
            job: s.job.as_ref().map(|j| JobView {
                version: j.version.clone(),
                stage: j.stage,
                percent: j.percent,
            }),
        }
    }

    /// The version on offer.
    pub fn version(&self) -> Option<String> {
        self.state().offer.as_ref().map(|o| o.version.clone())
    }

    /// Starts a check. `None` if there is one already. A check that somebody asked for
    /// doesn't wait for the other kind.
    pub fn ask(&self, asked: bool) -> Option<Check<'_, T>> {
        let mut s = self.state();
        if s.ended || s.waiting[usize::from(asked)] || (!asked && s.waiting[1]) {
            return None;
        }
        s.waiting[usize::from(asked)] = true;
        s.checks += 1;
        Some(Check {
            offers: self,
            number: s.checks,
            asked,
        })
    }

    /// Takes the offer away until another check finds it.
    pub fn later(&self, offer: u64) {
        let mut s = self.state();
        if s.offer.as_ref().is_some_and(|o| o.id == offer) {
            s.offer = None;
            s.revision += 1;
        }
    }

    /// The person wants to install `offer`, and said so in `window`.
    pub fn begin(&self, window: u64, offer: u64) -> Result<Job<'_, T>, &'static str> {
        let mut s = self.state();
        if s.ended || s.window != Some(window) {
            return Err(CLOSED);
        }
        if s.job.is_some() {
            return Err("An update is already on its way.");
        }
        let wanted = s.offer.as_ref().filter(|o| o.id == offer);
        let wanted = wanted.ok_or("That offer is out of date. Check for updates again.")?;
        let (version, what) = (wanted.version.clone(), wanted.what.clone());
        s.jobs += 1;
        let id = s.jobs;
        s.job = Some(Running {
            id,
            version,
            stage: Stage::Downloading,
            percent: None,
        });
        s.revision += 1;
        Ok(Job {
            offers: self,
            id,
            what,
        })
    }

    /// Stops the download, if `window` is the one that started it.
    pub fn cancel(&self, window: u64) {
        let mut s = self.state();
        if s.window == Some(window) && s.job.take().is_some() {
            s.revision += 1;
        }
    }
}

/// A check that is under way.
pub struct Check<'a, T: Clone> {
    offers: &'a Offers<T>,
    number: u64,
    asked: bool,
}

impl<T: Clone> Check<'_, T> {
    /// What GitHub said, with `None` for no newer version. `false` if a check that
    /// started later has already answered.
    pub fn answer(&self, found: Option<(String, T)>) -> bool {
        let mut s = self.offers.state();
        if self.number < s.answered {
            return false;
        }
        s.answered = self.number;
        s.revision += 1;
        // Always a new number, even for the same version. Its file or its signature may be
        // another one, and nobody has agreed to those yet.
        s.offers += 1;
        let id = s.offers;
        s.offer = found.map(|(version, what)| Offer { id, version, what });
        true
    }
}

impl<T: Clone> Drop for Check<'_, T> {
    fn drop(&mut self) {
        self.offers.state().waiting[usize::from(self.asked)] = false;
    }
}

/// A download, and then an installation, that one window asked for. It is over as soon
/// as that window closes, whatever happens with other windows later.
pub struct Job<'a, T: Clone> {
    offers: &'a Offers<T>,
    id: u64,
    pub what: T,
}

impl<T: Clone> Job<'_, T> {
    /// `None` once it is over.
    fn change<R>(&self, f: impl FnOnce(&mut Running) -> R) -> Option<R> {
        let mut s = self.offers.state();
        s.job.as_mut().filter(|j| j.id == self.id).map(f)
    }

    pub fn is_over(&self) -> bool {
        self.change(|_| ()).is_none()
    }

    /// `true` if the page would show something else now.
    pub fn set(&self, stage: Stage, percent: Option<u8>) -> bool {
        let mut s = self.offers.state();
        let job = s.job.as_mut().filter(|j| j.id == self.id);
        let Some(job) = job.filter(|j| (j.stage, j.percent) != (stage, percent)) else {
            return false;
        };
        (job.stage, job.percent) = (stage, percent);
        s.revision += 1;
        true
    }

    /// Does something only if it isn't over, and nothing can end it meanwhile.
    pub fn while_on(&self, f: impl FnOnce()) -> bool {
        self.change(|_| f()).is_some()
    }

    /// The last question before the installer starts. Once it says yes, closing the
    /// window comes too late.
    pub fn may_start(&self) -> bool {
        self.set(Stage::Starting, None)
    }
}

impl<T: Clone> Drop for Job<'_, T> {
    fn drop(&mut self) {
        let mut s = self.offers.state();
        if s.job.as_ref().is_some_and(|j| j.id == self.id) {
            s.job = None;
            s.revision += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offers() -> Offers<&'static str> {
        let o = Offers::default();
        o.open();
        o
    }

    fn found(o: &Offers<&'static str>, asked: bool, version: &'static str) -> u64 {
        let check = o.ask(asked).unwrap();
        assert!(check.answer(Some((version.into(), version))));
        o.view().offer.unwrap().id
    }

    fn offered(o: &Offers<&'static str>) -> Option<String> {
        o.view().offer.map(|o| o.version)
    }

    #[test]
    fn no_update_result_removes_previous_offer() {
        let o = offers();
        let id = found(&o, false, "0.2.0");
        let before = o.view().revision;
        assert!(o.ask(true).unwrap().answer(None));
        assert_eq!((offered(&o), o.version()), (None, None));
        assert!(o.view().revision > before);
        assert!(o.begin(1, id).is_err(), "it can still be installed");
    }

    #[test]
    fn late_automatic_response_cannot_replace_manual_result() {
        let o = offers();
        let automatic = o.ask(false).unwrap();
        found(&o, true, "0.3.0");
        assert!(!automatic.answer(Some(("0.2.0".into(), "0.2.0"))));
        assert_eq!(offered(&o).as_deref(), Some("0.3.0"));
        drop(automatic);
        // Nor can it take the offer away.
        let automatic = o.ask(false).unwrap();
        found(&o, true, "0.3.0");
        assert!(!automatic.answer(None));
        assert_eq!(offered(&o).as_deref(), Some("0.3.0"));
        drop(automatic);
        // If the later one failed, the earlier answer is the best there is.
        let automatic = o.ask(false).unwrap();
        drop(o.ask(true).unwrap());
        assert!(automatic.answer(Some(("0.4.0".into(), "0.4.0"))));
        assert_eq!(offered(&o).as_deref(), Some("0.4.0"));
    }

    #[test]
    fn active_download_version_remains_consistent() {
        let o = offers();
        let id = found(&o, false, "0.2.0");
        let job = o.begin(1, id).unwrap();
        let newer = found(&o, true, "0.3.0");
        job.set(Stage::Downloading, Some(40));
        let view = o.view();
        let shown = view.job.unwrap();
        assert_eq!((&*shown.version, shown.percent), ("0.2.0", Some(40)));
        assert_eq!(job.what, "0.2.0");
        // Nothing found, or put off, doesn't touch it either.
        o.later(newer);
        assert!(o.ask(true).unwrap().answer(None));
        assert_eq!(o.view().job.unwrap().version, "0.2.0");
        assert!(job.may_start());
    }

    #[test]
    fn download_failure_restores_controls() {
        let o = offers();
        let id = found(&o, false, "0.2.0");
        drop(o.begin(1, id).unwrap());
        let view = o.view();
        assert_eq!(view.job, None);
        assert_eq!(view.offer.unwrap().id, id);
        // So the same button works again.
        assert!(o.begin(1, id).is_ok());
        // A newer version that was found meanwhile is what is offered then.
        let job = o.begin(1, id).unwrap();
        found(&o, true, "0.3.0");
        drop(job);
        assert_eq!(offered(&o).as_deref(), Some("0.3.0"));
        assert!(o.begin(1, id).is_err());
    }

    /// A click counts only for the very answer that the page showed.
    #[test]
    fn an_approval_is_for_one_answer_only() {
        let o = offers();
        let answer = |what| {
            assert!(o.ask(true).unwrap().answer(Some(("0.2.0".into(), what))));
            o.view().offer.unwrap().id
        };
        let first = answer("one signature");
        // The same version with something else to download, and then exactly the same again.
        for what in ["another signature", "another address", "another address"] {
            let before = o.view();
            let id = answer(what);
            assert!(o.view().revision > before.revision, "the page isn't told");
            for stale in [first, before.offer.unwrap().id] {
                assert!(o.begin(1, stale).is_err(), "{what}");
                o.later(stale);
            }
            assert_eq!(o.begin(1, id).unwrap().what, what);
        }
        // One that is running keeps what was agreed to, whatever is found meanwhile.
        let id = o.view().offer.unwrap().id;
        let job = o.begin(1, id).unwrap();
        let newer = answer("a third signature");
        assert_eq!(job.what, "another address");
        assert!(!job.is_over());
        drop(job);
        assert!(o.begin(1, id).is_err());
        // A new window has to agree to the new one as well.
        assert!(o.close(1));
        let window = o.open();
        assert!(o.begin(window, id).is_err() && o.begin(1, newer).is_err());
        assert_eq!(o.begin(window, newer).unwrap().what, "a third signature");
    }

    #[test]
    fn closing_window_invalidates_download() {
        let o = offers();
        let id = found(&o, false, "0.2.0");
        let job = o.begin(1, id).unwrap();
        assert!(o.close(1));
        assert!(job.is_over() && !job.may_start() && !job.set(Stage::Waiting, None));
        assert!(o.begin(1, id).is_err(), "a window that is gone can't ask");
        // Ending the program does the same, for good.
        let o = offers();
        let id = found(&o, false, "0.2.0");
        let job = o.begin(1, id).unwrap();
        o.end();
        assert!(!job.may_start());
        o.open();
        assert!(o.begin(2, id).is_err() && o.ask(true).is_none());
    }

    #[test]
    fn reopening_window_cannot_reauthorize_download() {
        let o = offers();
        let id = found(&o, false, "0.2.0");
        let old = o.begin(1, id).unwrap();
        assert!(o.close(1));
        o.open();
        // Windows may only say now that the first one is gone.
        assert!(!o.close(1) && o.window() == Some(2));
        assert!(!old.may_start());
        // The offer is still there, and the new window can agree to it itself.
        let new = o.begin(2, id).unwrap();
        assert!(old.is_over() && !old.may_start());
        drop(old);
        assert!(new.may_start(), "the old one ended the new one");
        drop(new);
        // Opened again so fast that nothing saw it closed.
        let old = o.begin(2, id).unwrap();
        for _ in 0..50 {
            o.open();
        }
        assert!(!old.may_start());
        o.cancel(2);
        assert!(o.begin(2, id).is_err());
        assert!(o.begin(o.window().unwrap(), id).is_ok());
    }

    #[test]
    fn duplicate_install_requests_are_rejected() {
        let o = offers();
        let id = found(&o, false, "0.2.0");
        let job = o.begin(1, id).unwrap();
        assert!(o.begin(1, id).is_err());
        assert!(!job.is_over());
        drop(job);
        // Many at once.
        let jobs = std::thread::scope(|s| {
            let all: Vec<_> = (0..16).map(|_| s.spawn(|| o.begin(1, id).ok())).collect();
            let all: Vec<_> = all.into_iter().map(|t| t.join().unwrap()).collect();
            all.iter().flatten().count()
        });
        assert_eq!(jobs, 1);
    }

    #[test]
    fn one_check_of_a_kind_at_a_time() {
        let o = offers();
        let automatic = o.ask(false).unwrap();
        assert!(o.ask(false).is_none());
        let asked = o.ask(true).unwrap();
        assert!(o.ask(true).is_none());
        drop(automatic);
        assert!(o.ask(false).is_none(), "one that was asked for will do");
        drop(asked);
        assert!(o.ask(false).is_some());
    }

    #[test]
    fn stopping_it_or_putting_it_off() {
        let o = offers();
        let id = found(&o, false, "0.2.0");
        let job = o.begin(1, id).unwrap();
        o.cancel(7);
        assert!(!job.is_over(), "another window stopped it");
        o.cancel(1);
        assert!(job.is_over());
        drop(job);
        o.later(id + 1);
        assert!(o.version().is_some());
        o.later(id);
        assert!(o.version().is_none());
        // The same version, found again, is offered again.
        assert!(found(&o, true, "0.2.0") > id);
    }
}

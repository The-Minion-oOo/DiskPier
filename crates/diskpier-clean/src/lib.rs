//! Clears one folder at a time, and only what `diskpier-core` proves can be rebuilt.
//!
//! A preview remembers every file and folder that would go. Later, nothing else goes,
//! whatever a lock file or a setting says by then.
//!
//! The folder is checked again, moved aside in one step, emptied of anything that
//! belongs to the person, and only then deleted. A note on disk says how far it got and
//! what stays, and a list says what may go. So a crash or power cut can be finished or
//! undone, and finishing deletes nothing that was saved or changed in between.
//!
//! The space that came back is counted from the files right before they are deleted, and
//! never taken from a preview.
//!
//! For tests, a [`Store`] can be limited to folders below one that holds a file named
//! [`PRACTICE`].

mod busy;
mod list;
mod log;
mod plan;
#[cfg(test)]
mod tests;
mod win;

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fmt,
    fs::{self, File, TryLockError},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
    sync::OnceLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub use busy::Busy;
use diskpier_core::{
    Control, Facts, Item, Kept, Places, Verdict,
    inside::{self, Kind},
    report_one,
    save::{is_brief, patient, save},
    space, verbatim,
};
use list::{CARGO_TAG, Digest, List};
pub use log::Entry;
use log::Line;
use plan::{Gone, Plan, Space};
pub use win::Identity;
use win::{Program, hold, identity, move_new, open_to_delete};
pub use win::{Rights, delete, identity_of, rights};

/// Marks a folder that holds made-up projects.
pub const PRACTICE: &str = ".diskpier-practice";
/// How long a folder has to be left alone before it can be cleared.
pub const QUIET: Duration = Duration::from_secs(600);

/// Why a folder was left alone.
#[derive(Debug)]
pub enum Skip {
    NotPractice,
    /// It isn't there any more.
    Gone,
    /// It is no longer the folder that was looked at, or is reached through a link.
    Moved,
    /// Something in it would go now that wasn't in the preview.
    Changed,
    /// The label isn't Rebuildable any more. Holds the reasons.
    NotRebuildable(Vec<String>),
    Busy(Busy),
    /// Windows refused to move it, most likely because something has it open.
    Open,
    /// It's on another drive than DiskPier's own folder.
    OtherDrive,
    /// The person stopped it before anything changed.
    Stopped,
    /// Something went wrong, and the folder is as it was.
    Failed(io::Error),
    /// Something went wrong partway. [`Store::leftovers`] has what is left to do.
    Unfinished(io::Error),
}

impl From<io::Error> for Skip {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::Interrupted => Self::Stopped,
            _ => Self::Failed(e),
        }
    }
}

impl fmt::Display for Skip {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NotPractice => write!(f, "Only practice folders can be cleared right now."),
            Self::Gone => write!(f, "It isn't there any more."),
            Self::Moved => write!(f, "The folder changed since you looked at it."),
            Self::Changed => write!(
                f,
                "Something changed since you looked, and more would be cleared now. Look again first."
            ),
            Self::NotRebuildable(why) => write!(f, "This can't be cleared. {}", why.join(" ")),
            Self::Busy(Busy::Running(p)) => write!(f, "A program is using {}.", p.display()),
            Self::Busy(Busy::Working { program, folder }) => {
                let name = program.file_stem().unwrap_or_default().to_string_lossy();
                write!(
                    f,
                    "{name} is running in {}. Stop it first.",
                    folder.display()
                )
            }
            Self::Busy(Busy::Unclear(program)) => {
                let name = program.file_stem().unwrap_or_default().to_string_lossy();
                write!(
                    f,
                    "{name} is running, and Windows won't say in which folder. Stop it first."
                )
            }
            Self::Busy(Busy::Building) => write!(f, "A build is running."),
            Self::Busy(Busy::JustChanged(p)) => write!(f, "{} changed a moment ago.", p.display()),
            Self::Open => write!(
                f,
                "Something has this folder open, or Windows won't let DiskPier move it."
            ),
            Self::OtherDrive => write!(f, "Folders on this drive can't be cleared yet."),
            Self::Stopped => write!(f, "Stopped. Nothing changed here."),
            Self::Failed(e) => write!(f, "Something went wrong, and it is as it was: {e}"),
            Self::Unfinished(e) => write!(f, "Clearing stopped partway: {e}"),
        }
    }
}

/// What would happen, and proof of which folder and files it was about.
#[derive(Debug)]
pub struct Preview {
    /// Its project name can be wrong, because only this one place was looked at. The
    /// bytes are the space that should come back.
    pub item: Item,
    /// Bytes that won't come back, because other folders use the same files.
    pub shared: u64,
    /// What the files that go add up to. Small and compressed files take less space.
    pub size: u64,
    space: Space,
    identity: Identity,
    parts: Vec<Part>,
}

/// The space that should come back from clearing all of these, and what won't. Files with
/// names in more than one of them only count once.
pub fn together<'a>(all: impl IntoIterator<Item = &'a Preview>) -> (u64, u64) {
    let mut space = Space::default();
    for one in all {
        space.join(&one.space);
    }
    space.split()
}

/// A folder that is cleared in one go.
#[derive(Debug)]
struct Part {
    path: PathBuf,
    kind: Kind,
    identity: Identity,
    plan: Plan,
    space: Space,
}

/// What previews of several folders have in common, so it's found out only once. Keep it
/// only for as long as that takes.
pub struct Session<'a> {
    places: &'a Places,
    control: &'a Control,
    facts: Facts,
    ask: Ask,
    programs: OnceLock<Vec<Program>>,
}

/// Tests can wait less long, and say which programs are running.
#[derive(Clone, Copy)]
struct Ask {
    quiet: Duration,
    programs: fn() -> io::Result<Vec<Program>>,
}

const REAL: Ask = Ask {
    quiet: QUIET,
    programs: win::running_programs,
};

impl<'a> Session<'a> {
    /// `control` can stop a preview that is under way.
    pub fn new(places: &'a Places, control: &'a Control) -> Self {
        Self::with(places, control, REAL)
    }
    fn with(places: &'a Places, control: &'a Control, ask: Ask) -> Self {
        Self {
            places,
            control,
            facts: Facts::default(),
            ask,
            programs: OnceLock::new(),
        }
    }
    fn programs(&self) -> io::Result<&[Program]> {
        if let Some(known) = self.programs.get() {
            return Ok(known);
        }
        let found = (self.ask.programs)()?;
        Ok(self.programs.get_or_init(|| found))
    }
    /// Checks a folder again from scratch. Changes nothing.
    pub fn preview(&self, path: &Path) -> Result<Preview, Skip> {
        self.check(path, Some(&self.facts))
    }

    fn check(&self, path: &Path, facts: Option<&Facts>) -> Result<Preview, Skip> {
        let before = identity(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Skip::Gone,
            _ => Skip::Failed(e),
        })?;
        let real = fs::canonicalize(verbatim(path))?;
        if !(real.as_os_str()).eq_ignore_ascii_case(verbatim(path).as_os_str()) {
            return Err(Skip::Moved);
        }
        let project = path.parent().ok_or(Skip::Moved)?;
        let mut item = report_one(path, self.places, self.control, facts)?
            .ok_or_else(|| Skip::NotRebuildable(vec!["DiskPier doesn't know it.".into()]))?;
        let Some(kind) = item.kind.filter(|_| item.verdict == Verdict::Rebuildable) else {
            return Err(Skip::NotRebuildable(item.why));
        };
        let programs = self.programs()?;
        if let Some(busy) = busy::tool(kind, path, programs) {
            return Err(Skip::Busy(busy));
        }

        // What stays beside the parts was counted for the label.
        let (found, beside) = inside::parts(kind, path)?;
        item.kept.retain(|k| beside.contains(&k.path));
        let drive = before.drive();
        let (parts, contents) = plan::while_reading(drive, |asking| {
            let mut parts = Vec::new();
            for part in found {
                let around = match kind {
                    Kind::Packages | Kind::WebCache | Kind::Gradle | Kind::DotNet => project,
                    _ => &part.path,
                };
                if let Some(busy) = busy::program(&part.path, around, programs) {
                    return Err(Skip::Busy(busy));
                }
                if busy::downloading(&part.path)? {
                    return Err(Skip::Busy(Busy::Building));
                }
                asking.next_part(&part.path);
                let (part, kept) = self.plan(part, kind, project, asking)?;
                item.kept.extend(kept);
                parts.push(part);
            }
            Ok(parts)
        });
        let (mut parts, contents): (Vec<Part>, _) = (parts?, contents?);
        let mut space = Space::default();
        // There are fewer of these if nothing goes in the last parts.
        for (part, (goes, holds)) in parts.iter_mut().zip(contents) {
            space.join(&holds);
            (part.plan.goes, part.space) = (goes, holds);
        }
        parts.retain(|p| !p.plan.goes.is_empty());
        if parts.is_empty() {
            return Err(Skip::NotRebuildable(vec!["Everything in it stays.".into()]));
        }
        (item.kept).sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
        let (back, shared) = space.split();
        item.bytes = back;
        if identity(path)? != before {
            return Err(Skip::Moved);
        }
        Ok(Preview {
            item,
            shared,
            size: space.size(),
            space,
            identity: before,
            parts,
        })
    }

    /// Goes through everything in one part once. Returns what stays as well, with its size.
    fn plan(
        &self,
        part: inside::Part,
        kind: Kind,
        project: &Path,
        asking: &mut plan::Asking,
    ) -> Result<(Part, Vec<Kept>), Skip> {
        let (now, top) = (SystemTime::now(), part.path.clone());
        let identity = identity(&top)?;
        let mut busy = None;
        // What stays, by the folder it is in, until the whole list is known.
        let mut left: Vec<(PathBuf, u64)> = Vec::new();
        let stays = part.look(project, true, &mut |e| {
            if self.control.is_stopped() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            busy = busy::inside(e, now, self.ask.quiet)?;
            if busy.is_some() {
                return Err(io::ErrorKind::ResourceBusy.into());
            }
            let inside = e.path.strip_prefix(&top).map_err(io::Error::other)?;
            if !e.goes {
                left.push((inside.to_owned(), if e.folder { 0 } else { e.meta.len() }));
            } else if inside != Path::new("") {
                asking.about(inside.to_owned());
            }
            Ok(())
        });
        if let Some(busy) = busy {
            return Err(Skip::Busy(busy));
        }
        let mut kept: HashMap<PathBuf, u64> = HashMap::new();
        for path in stays? {
            let inside = path.strip_prefix(&top).map_err(io::Error::other)?;
            kept.insert(inside.to_owned(), 0);
        }
        for (inside, bytes) in left {
            // The whole folder stays, so this is in the list or below something that is.
            let above = inside.ancestors().find(|p| kept.contains_key(*p));
            let above = above.ok_or_else(|| io::Error::other("something has no owner"))?;
            *kept.entry(above.to_owned()).or_default() += bytes;
        }
        let part = Part {
            path: top.clone(),
            kind,
            identity,
            plan: Plan {
                goes: List::default(),
                stays: kept.keys().cloned().collect(),
            },
            space: Space::default(),
        };
        let kept = kept.into_iter().map(|(inside, bytes)| Kept {
            path: match inside == Path::new("") {
                true => top.clone(),
                false => top.join(inside),
            },
            bytes,
        });
        Ok((part, kept.collect()))
    }
}

/// Checks one folder again from scratch. Changes nothing.
pub fn preview(path: &Path, places: &Places) -> Result<Preview, Skip> {
    Session::new(places, &Control::default()).preview(path)
}

/// How far clearing got with one folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Cleared,
    /// It went wrong here. [`Cleared::problem`] says how.
    Stopped,
    /// Not started, so it is as it was.
    Untouched,
}

/// One folder in a download cache, or the whole build folder.
#[derive(Debug)]
pub struct Section {
    pub path: PathBuf,
    pub progress: Progress,
    /// The space that its files took, or still take. Files that are used elsewhere too
    /// don't count.
    pub bytes: u64,
}

/// What really happened.
#[derive(Debug)]
pub struct Cleared {
    /// The space that should come back: that of each file of which the last name was deleted.
    pub bytes: u64,
    /// The space of files that lost a name here and have another one elsewhere, so it stays
    /// in use. If more folders follow, [`Store::end`] knows better.
    pub shared: u64,
    /// The space of files that should have gone but changed at the last moment, so they stayed.
    pub left: u64,
    /// What those files added up to. Small and compressed ones take less space.
    pub size: u64,
    /// How much more free space the drive has. Other programs change this all the time.
    pub gained: i64,
    /// Where the person's own things are now.
    pub kept: Vec<PathBuf>,
    pub sections: Vec<Section>,
    /// Why it stopped after some of the sections were cleared.
    pub problem: Option<Skip>,
    /// Its number in this clearing, for [`Store::end`].
    pub place: u32,
}

/// DiskPier's own folder for clearing. Only one can be open at a time.
#[derive(Debug)]
pub struct Store {
    folder: PathBuf,
    log: PathBuf,
    practice: bool,
    /// When this clearing started, and how many places it has cleared so far.
    run: (u64, u32),
    /// What this clearing deleted so far.
    gone: Gone,
    lock: File,
}

/// A clearing that stopped partway.
#[derive(Debug)]
pub struct Unfinished {
    id: String,
    pub path: PathBuf,
    kind: Option<Kind>,
    identity: Identity,
    /// Deleting had begun, so it can be finished but not undone.
    pub deleting: bool,
    /// The person's own things, relative to `path`.
    mine: Vec<PathBuf>,
    /// Everything that may be deleted. Notes from before 0.1.0 don't have it, or one that says
    /// too little.
    digest: Option<Digest>,
    /// What the history will say. Notes from before 0.1.0 don't have it either.
    line: Option<Line>,
    /// Whether the list of what may go is there, once deleting has begun.
    listed: bool,
}

impl Unfinished {
    /// Whether DiskPier still knows what may be deleted. If not, [`Store::put_back`] or
    /// [`Store::put_back_rest`] is all that can be done.
    pub fn can_finish(&self) -> bool {
        match self.deleting {
            true => self.listed,
            false => self.digest.is_some(),
        }
    }
}

/// What an earlier run left behind.
#[derive(Debug, Default)]
pub struct Leftovers {
    pub jobs: Vec<Unfinished>,
    /// Folders whose note is missing or damaged. DiskPier never deletes these.
    pub lost: Vec<PathBuf>,
}

/// Points in a clearing. Tests stop or interfere at each one.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Checked,
    Noted,
    Moved,
    /// Before each of the person's own things goes back.
    Returning,
    Returned,
    /// Before the list of what may go is saved.
    Listing,
    Deleting,
    /// Before each file or folder is deleted.
    Removing,
}

type Hook<'a> = &'a mut dyn FnMut(Step) -> io::Result<()>;

const LOG: &str = "cleared.jsonl";
/// How often DiskPier gives back what somebody adds while it is deleting.
const ROUNDS: usize = 5;

/// What was cleared so far, newest first. `folder` is the one a [`Store`] gets.
pub fn history(folder: &Path, practice: bool) -> Vec<Entry> {
    log::read(&match practice {
        true => folder.join("practice").join(LOG),
        false => folder.with_file_name(LOG),
    })
}

fn seconds() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_secs()
}

impl Store {
    /// Fails with [`io::ErrorKind::ResourceBusy`] if another DiskPier is open, and with
    /// [`io::ErrorKind::PermissionDenied`] if this one has too many rights, or may have.
    pub fn new(folder: PathBuf) -> io::Result<Self> {
        Self::open(folder, false, rights())
    }
    /// The same, but it refuses every folder that isn't below one holding [`PRACTICE`]. It
    /// has a folder of its own, so it never sees what a real clearing left behind.
    pub fn practice(folder: PathBuf) -> io::Result<Self> {
        Self::open(folder.join("practice"), true, rights())
    }
    fn open(folder: PathBuf, practice: bool, rights: Rights) -> io::Result<Self> {
        // Undoing and finishing need a store too, so this covers everything that moves
        // or deletes.
        if let Some(why) = rights.refusal() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
        }
        fs::create_dir_all(folder.join("holding"))?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Self {
                log: match practice {
                    true => folder.join(LOG),
                    false => folder.with_file_name(LOG),
                },
                folder,
                practice,
                run: (seconds(), 0),
                gone: Gone::default(),
                lock,
            }),
            Err(TryLockError::WouldBlock) => Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "DiskPier is already clearing something",
            )),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
    fn may_touch(&self, path: &Path) -> bool {
        !self.practice || path.ancestors().skip(1).any(|p| p.join(PRACTICE).is_file())
    }
    fn holding(&self, id: &str) -> PathBuf {
        self.folder.join("holding").join(id)
    }
    fn note(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.note"))
    }
    fn list(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.list"))
    }
    /// The note goes first. A list without one means nothing.
    fn forget(&self, id: &str) -> io::Result<()> {
        fs::remove_file(self.note(id))?;
        let _ = fs::remove_file(self.list(id));
        Ok(())
    }

    /// What is cleared from now on is one entry in the history. All previews for it have to be
    /// there already.
    pub fn begin(&mut self) {
        list::begin();
        self.run = (seconds().max(self.run.0 + 1), 0);
        self.gone = Gone::default();
    }

    /// What [`Cleared::shared`] is in the end, by [`Cleared::place`], for everything since
    /// [`Store::begin`]. Each file counts once, and not at all if a later folder had its last
    /// name.
    pub fn end(&mut self) -> HashMap<u32, u64> {
        std::mem::take(&mut self.gone).all_shared()
    }

    /// Clears what a preview showed, and nothing else. Any error but [`Skip::Unfinished`]
    /// means that nothing was cleared. If only some sections of a download cache could be
    /// cleared, that isn't an error, and [`Cleared::problem`] says what went wrong.
    ///
    /// `control` can stop it while it still checks. After that, this folder is finished.
    pub fn clear(
        &mut self,
        seen: &Preview,
        places: &Places,
        control: &Control,
    ) -> Result<Cleared, Skip> {
        self.run(seen, &Session::new(places, control), &mut |_| Ok(()))
    }

    fn run(&mut self, seen: &Preview, session: &Session, at: Hook) -> Result<Cleared, Skip> {
        let path = &seen.item.path;
        if !self.may_touch(path) {
            return Err(Skip::NotPractice);
        }
        let mut now = session.check(path, None)?;
        if now.identity != seen.identity {
            return Err(Skip::Moved);
        }
        // Less may go than before, but never more.
        for part in &mut now.parts {
            let before = seen.parts.iter().find(|p| p.path == part.path);
            let before = before.ok_or(Skip::Changed)?;
            if before.identity != part.identity {
                return Err(Skip::Moved);
            }
            if !part.plan.goes.agree_with(&before.plan.goes) {
                return Err(Skip::Changed);
            }
        }
        if identity(&self.folder)?.drive() != now.identity.drive() {
            return Err(Skip::OtherDrive);
        }
        at(Step::Checked)?;

        let free = space(&self.folder)?.free;
        let whole = !now.item.kind.is_some_and(Kind::is_cache);
        let tops: Vec<&Path> = now.parts.iter().map(|p| p.path.as_path()).collect();
        // What stays beside the parts, or in one that is left alone, doesn't move.
        let still = |k: &&Kept| !tops.iter().any(|top| k.path.starts_with(top));
        self.run.1 += 1;
        self.gone.next_folder(self.run.1);
        let mut out = Cleared {
            bytes: 0,
            shared: 0,
            left: 0,
            size: 0,
            gained: 0,
            kept: (now.item.kept.iter().filter(still))
                .map(|k| k.path.clone())
                .filter(|_| !whole)
                .collect(),
            sections: Vec::new(),
            problem: None,
            place: self.run.1,
        };
        for part in now.parts {
            // A file with a name in two sections comes back with the second one.
            let mut section = Section {
                path: part.path.clone(),
                progress: Progress::Untouched,
                bytes: part.space.after(&self.gone),
            };
            if out.problem.is_none() {
                let mut gone = self.gone.clone();
                match self.one(part, &mut gone, at) {
                    Ok(kept) => {
                        section.progress = Progress::Cleared;
                        section.bytes = gone.back() - self.gone.back();
                        self.gone = gone;
                        out.kept.extend(kept);
                    }
                    // Nothing was cleared before this, so there is nothing else to tell.
                    Err(e) if out.sections.is_empty() => return Err(e),
                    // What went of this one counts when the rest of it is settled.
                    Err(e) => {
                        section.progress = Progress::Stopped;
                        out.problem = Some(e);
                    }
                }
            }
            out.sections.push(section);
        }
        // The files are gone, whatever this says.
        let after = space(&self.folder).map_or(free, |s| s.free);
        out.gained = after as i64 - free as i64;
        (out.bytes, out.size) = (self.gone.back(), self.gone.size());
        (out.shared, out.left) = (self.gone.shared().0, self.gone.kept());
        Ok(out)
    }

    /// `gone` also gets what this deletes.
    fn one(&mut self, part: Part, gone: &mut Gone, at: Hook) -> Result<Vec<PathBuf>, Skip> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let id = format!("{:x}", time.as_nanos());
        let mut job = Unfinished {
            line: Some(Line {
                at: self.run.0,
                // Nobody knows before it's deleted.
                bytes: 0,
                places: 1,
                id: Some(id.clone()),
                place: Some(self.run.1),
            }),
            id,
            path: part.path.clone(),
            kind: Some(part.kind).filter(|k| !k.is_cache()),
            identity: part.identity,
            deleting: false,
            // On disk before anything moves, so none is forgotten after a crash.
            mine: part.plan.stays.clone(),
            digest: Some(part.plan.goes.digest()),
            listed: false,
        };
        self.write(&job)?;
        if win::look(&self.note(&job.id))?.entry == 0 {
            self.forget(&job.id)?;
            return Err(Skip::Failed(io::Error::new(
                io::ErrorKind::Unsupported,
                "Windows keeps no journal of this drive, so DiskPier can't tell whether your files were changed",
            )));
        }
        at(Step::Noted)?;

        let held = self.holding(&job.id);
        if let Err(e) = patient(|| move_new(&job.path, &held)) {
            fs::remove_file(self.note(&job.id))?;
            return Err(if is_brief(&e) {
                Skip::Open
            } else {
                Skip::Failed(e)
            });
        }
        // Whatever was moved has to be the very folder that was checked.
        if identity(&held).ok() != Some(job.identity) {
            patient(|| move_new(&held, &job.path)).map_err(Skip::Unfinished)?;
            fs::remove_file(self.note(&job.id))?;
            return Err(Skip::Moved);
        }
        let agreed = Some((part.plan.goes, gone));
        let done = at(Step::Moved).and_then(|()| self.complete(&mut job, agreed, at));
        done.map_err(|e| {
            if !job.deleting && self.put_back(&job).is_ok() {
                Skip::Failed(e)
            } else {
                Skip::Unfinished(e)
            }
        })
    }

    /// Gives back what belongs to the person, then deletes the rest, file by file.
    /// Without an `agreed` list, the note and the list on disk have to fit what is there.
    /// The [`Gone`] beside it counts what this deletes.
    fn complete(
        &mut self,
        job: &mut Unfinished,
        agreed: Option<(List, &mut Gone)>,
        at: Hook,
    ) -> io::Result<Vec<PathBuf>> {
        let held = self.holding(&job.id);
        let other = || io::Error::other("this isn't the folder that was moved here");
        if identity(&held)? != job.identity {
            return Err(other());
        }
        let mut own = Gone::default();
        let (agreed, gone) = match agreed {
            Some((list, gone)) => (Some(list), gone),
            None => (None, &mut own),
        };
        // Counted from here, and what an earlier try deleted.
        let (start, mut before) = (gone.back(), 0);
        let list = if job.deleting {
            let list = List::read(&self.list(&job.id)).ok_or_else(|| {
                io::Error::other(
                    "DiskPier can't tell any more what you agreed to, so it deletes nothing else. What is left can be put back",
                )
            })?;
            let mut there = Vec::new();
            plan::walk(&held, &[], &mut |inside| there.push(inside))?;
            before = list.freed(&there, &self.lock);
            list
        } else {
            let list = match agreed {
                // Nobody gets to the folder by its old name any more, so this finds
                // everything that was added since the last check.
                Some(mut list) => {
                    let mut there = Vec::new();
                    plan::walk(&held, &job.mine, &mut |inside| there.push(inside))?;
                    let (fewer, mut others) = list.keep_only(there);
                    // With a folder, everything in it goes back.
                    let new: HashSet<PathBuf> = others.iter().cloned().collect();
                    others.retain(|o| !o.ancestors().skip(1).any(|above| new.contains(above)));
                    if fewer || !others.is_empty() {
                        job.mine.extend(others);
                        job.digest = Some(list.digest());
                        // On disk before the first move, for the same reason.
                        self.write(job)?;
                    }
                    list
                }
                None => {
                    let (list, _) = plan::contents(job.identity.drive(), &held, &job.mine)?;
                    if !job.digest.is_some_and(|d| d.fits(&list.digest())) {
                        return Err(io::Error::other(
                            "it holds something that wasn't there when you agreed, so it can only be put back",
                        ));
                    }
                    list
                }
            };
            give_back_mine(job, &held, at)?;
            at(Step::Returned)?;
            match at(Step::Listing).and_then(|()| list.save(&self.list(&job.id))) {
                // A full drive is what DiskPier is for. The list in memory is enough to
                // delete nothing else. After a crash, the rest can only be put back.
                Err(e) if e.kind() == io::ErrorKind::StorageFull => {
                    let _ = fs::remove_file(self.list(&job.id));
                }
                done => done?,
            }
            job.deleting = true;
            if let Err(e) = self.write(job) {
                job.deleting = false;
                return Err(e);
            }
            list
        };
        at(Step::Deleting)?;
        for _ in 0..ROUNDS {
            let top = patient(|| open_to_delete(&held))?;
            if identity_of(&top)? != job.identity {
                return Err(other());
            }
            let removing = &mut || at(Step::Removing);
            let mut others = list::delete(&held, top, &list, gone, removing)?;
            if let Some(line) = &mut job.line {
                line.bytes = before + gone.back() - start;
            }
            if !exists(&held) {
                self.record(job);
                return Ok(job.mine.iter().map(|m| job.path.join(m)).collect());
            }
            if others.is_empty() && win::has_streams(&open_to_delete(&held)?)? {
                // Only what is attached to the folder itself is left.
                let rest = merge(&held, &job.path)?;
                self.record(job);
                let mine = job.mine.iter().map(|m| job.path.join(m));
                return Ok(mine.chain([rest]).collect());
            }
            // After a crash, the note knows some that aren't back yet.
            others.retain(|o| !job.mine.contains(o) || exists(&job.path.join(o)));
            // Nobody agreed to these, so they go back to where the folder was.
            job.mine.extend(others);
            self.write(job)?;
            give_back_mine(job, &held, at)?;
        }
        Err(io::Error::other("something keeps saving files in it"))
    }

    /// Adds a finished clearing to the history, and only then forgets about it. If that
    /// fails, the note stays, and [`Store::leftovers`] tries again.
    fn record(&self, job: &Unfinished) {
        let line = job.line.as_ref();
        let _ = match line.is_none_or(|l| log::add(&self.log, l).is_ok()) {
            true => self.forget(&job.id),
            // With how much it was, in case there is no list.
            false => self.write(job),
        };
    }

    /// Clearings that a crash or power cut interrupted.
    pub fn leftovers(&mut self) -> io::Result<Leftovers> {
        let mut out = Leftovers::default();
        for file in fs::read_dir(&self.folder)? {
            let name = file?.file_name().to_string_lossy().into_owned();
            // A note that was still being written. The one it would have replaced counts.
            if name.ends_with(".draft") {
                fs::remove_file(self.folder.join(&name))?;
            }
            if let Some(id) = name.strip_suffix(".note") {
                let held = exists(&self.holding(id));
                let mut job = fs::read_to_string(self.note(id))
                    .ok()
                    .and_then(|t| read_note(id, &t));
                if let Some(job) = &mut job {
                    job.listed = List::read(&self.list(id)).is_some();
                }
                match job {
                    Some(job) if held => out.jobs.push(job),
                    // It was all deleted, but the history may not say so yet.
                    Some(mut job) if job.deleting => {
                        let list = List::read(&self.list(id));
                        if let Some((list, line)) = list.zip(job.line.as_mut()) {
                            line.bytes = list.freed(&[], &self.lock);
                        }
                        self.record(&job);
                    }
                    // Stopped before the folder was moved, or after it was put back.
                    Some(_) => self.forget(id)?,
                    None => {}
                }
            }
            if let Some(id) = name.strip_suffix(".list")
                && !exists(&self.note(id))
            {
                let _ = fs::remove_file(self.list(id));
            }
        }
        for folder in inside::list(&self.folder.join("holding"))? {
            if !out.jobs.iter().any(|j| self.holding(&j.id) == folder.path) {
                out.lost.push(folder.path);
            }
        }
        Ok(out)
    }

    /// Where the folder is until this is settled.
    pub fn held(&self, job: &Unfinished) -> PathBuf {
        self.holding(&job.id)
    }

    /// Deletes the rest of what the person agreed to. Anything else goes back, and is at the
    /// end of what this returns.
    pub fn finish(&mut self, mut job: Unfinished) -> io::Result<Vec<PathBuf>> {
        if !self.may_touch(&job.path) {
            return Err(io::Error::other("only practice folders can be cleared"));
        }
        self.complete(&mut job, None, &mut |_| Ok(()))
    }

    /// Puts the folder back as it was. Fails once deleting has begun.
    pub fn put_back(&mut self, job: &Unfinished) -> io::Result<()> {
        if job.deleting {
            return Err(io::Error::other("some of it is already deleted"));
        }
        self.undo(job)
    }

    /// Puts back what is left of a folder that DiskPier had begun to delete, if it can't be
    /// finished.
    pub fn put_back_rest(&mut self, job: &Unfinished) -> io::Result<()> {
        if !job.deleting || job.can_finish() {
            return Err(io::Error::other("it can still be finished"));
        }
        self.undo(job)
    }

    fn undo(&self, job: &Unfinished) -> io::Result<()> {
        if !self.may_touch(&job.path) {
            return Err(io::Error::other("only practice folders can be cleared"));
        }
        let held = self.holding(&job.id);
        if identity(&held)? != job.identity {
            return Err(io::Error::other(
                "this isn't the folder that was moved here",
            ));
        }
        let project = job.path.parent().unwrap_or(&job.path);
        let _held = patient(|| hold(project))?;
        merge(&held, &job.path)?;
        self.forget(&job.id)
    }

    /// Written under another name first, so there is never half a note.
    fn write(&self, job: &Unfinished) -> io::Result<()> {
        let mut lines = vec![
            "diskpier 3".to_owned(),
            if job.deleting { "deleting" } else { "moving" }.to_owned(),
            job.kind.map_or("whole".to_owned(), |k| format!("{k:?}")),
            job.identity.text(),
            text(&job.path),
            job.digest.unwrap_or_default().text(),
            serde_json::to_string(&job.line)?,
        ];
        for m in &job.mine {
            lines.push(text(m));
        }
        lines.push("end".to_owned());
        let draft = self.folder.join(format!("{}.draft", job.id));
        save(&self.note(&job.id), &draft, |out| {
            out.write_all((lines.join("\n") + "\n").as_bytes())
        })
    }
}

/// A path for a note. Windows allows names that aren't proper text. Those are numbers here,
/// after a `?`, which no name can have.
fn text(path: &Path) -> String {
    let numbers = || path.as_os_str().encode_wide().map(|n| format!("{n:04x}"));
    path.to_str().map_or_else(
        || format!("?{}", numbers().collect::<String>()),
        str::to_owned,
    )
}

fn from_text(text: &str) -> Option<PathBuf> {
    let Some(numbers) = text.strip_prefix('?') else {
        return Some(PathBuf::from(text));
    };
    let (all, rest) = numbers.as_bytes().as_chunks::<4>();
    let number = |n: &[u8; 4]| u16::from_str_radix(str::from_utf8(n).ok()?, 16).ok();
    let all: Vec<u16> = all.iter().map(number).collect::<Option<_>>()?;
    rest.is_empty().then(|| OsString::from_wide(&all).into())
}

fn read_note(id: &str, text: &str) -> Option<Unfinished> {
    let lines: Vec<&str> = text.strip_suffix("\nend\n")?.split('\n').collect();
    // The first version said nothing about what may go, or how much that is.
    let (digest, line, [stage, kind, identity, path], mine) = match &lines[..] {
        ["diskpier 3", a, b, c, d, digest, line, mine @ ..] => {
            // The first kind had two numbers and knew only names, dates and sizes.
            let digest = match digest.matches('-').count() {
                1 => None,
                _ => Some(Digest::from_text(digest)?),
            };
            let line = serde_json::from_str(line).ok()?;
            (digest, line, [a, b, c, d], mine)
        }
        ["diskpier 2", a, b, c, d, mine @ ..] => (None, None, [a, b, c, d], mine),
        _ => return None,
    };
    let kinds = [
        Kind::Cargo,
        Kind::Packages,
        Kind::WebCache,
        Kind::Gradle,
        Kind::DotNet,
    ];
    let kind = match *kind {
        "whole" => None,
        k => Some(kinds.into_iter().find(|x| format!("{x:?}") == k)?),
    };
    // Every one of them has to lead somewhere inside the folder.
    let plain = |m: &Path| m.components().all(|c| matches!(c, Component::Normal(_)));
    let mine: Vec<PathBuf> = mine.iter().map(|m| from_text(m)).collect::<Option<_>>()?;
    Some(Unfinished {
        id: id.to_owned(),
        path: from_text(path).filter(|p| p.is_absolute())?,
        kind,
        identity: Identity::from_text(identity)?,
        deleting: match *stage {
            "deleting" => true,
            "moving" => false,
            _ => return None,
        },
        mine: Some(mine).filter(|m| m.iter().all(|m| plain(m)))?,
        digest,
        line,
        listed: false,
    })
}

/// Moves the person's own things out of a folder that was moved aside.
fn give_back_mine(job: &mut Unfinished, held: &Path, at: Hook) -> io::Result<()> {
    if job.mine.is_empty() {
        return Ok(());
    }
    // From here on, nothing can put a link in the way of what goes back.
    let _held = job.path.parent().map(hold_new).transpose()?;
    for part in &mut job.mine {
        at(Step::Returning)?;
        let (from, to) = (held.join(&*part), job.path.join(&*part));
        // After a crash, some of them are back already.
        if exists(&from) {
            let to = give_back(&from, &to)?;
            let inside = to.strip_prefix(&job.path).map_err(io::Error::other)?;
            *part = inside.to_owned();
        }
    }
    // Without its marker, Cargo's folder wouldn't be recognised next time.
    let tag = (held.join(CARGO_TAG), job.path.join(CARGO_TAG));
    if job.kind == Some(Kind::Cargo) && exists(&tag.0) && !exists(&tag.1) {
        let _held = patient(|| hold(&job.path))?;
        patient(|| move_new(&tag.0, &tag.1))?;
    }
    Ok(())
}

fn exists(path: &Path) -> bool {
    // An error other than "not found" means something is there.
    !fs::symlink_metadata(verbatim(path)).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// Makes a folder if it's gone, and holds it. Nothing is made through a link either.
fn hold_new(folder: &Path) -> io::Result<File> {
    let there = folder.ancestors().find(|p| exists(p)).unwrap_or(folder);
    let _held = patient(|| hold(there))?;
    fs::create_dir_all(verbatim(folder))?;
    patient(|| hold(folder))
}

/// Moves something back to where it was. If a new build already made something
/// with that name, both stay.
fn give_back(from: &Path, to: &Path) -> io::Result<PathBuf> {
    let _held = hold_new(to.parent().unwrap_or(to))?;
    let name = to
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut target = to.to_owned();
    for n in 1..100 {
        if !exists(&target) {
            patient(|| move_new(from, &target))?;
            return Ok(target);
        }
        target.set_file_name(format!("{name} (kept {n})"));
    }
    Err(io::Error::other(format!("{} already exists", to.display())))
}

/// Moves everything in `from` into `to` without replacing anything. Returns where `from` is
/// now.
fn merge(from: &Path, to: &Path) -> io::Result<PathBuf> {
    let folder = |p: &Path| fs::symlink_metadata(verbatim(p)).map(|m| m.is_dir());
    match folder(to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return patient(|| move_new(from, to)).map(|()| to.to_owned());
        }
        Err(e) => return Err(e),
        Ok(both) if both && folder(from)? => {}
        Ok(_) => return give_back(from, to),
    }
    let _held = patient(|| hold(to))?;
    for e in inside::list(from)? {
        merge(&e.path, &to.join(e.path.file_name().unwrap_or_default()))?;
    }
    if win::has_streams(&open_to_delete(from)?)? {
        return give_back(from, to);
    }
    fs::remove_dir(verbatim(from)).map(|()| to.to_owned())
}

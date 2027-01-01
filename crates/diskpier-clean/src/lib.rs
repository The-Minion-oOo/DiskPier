//! Clears one folder at a time, and only what `diskpier-core` proves can be rebuilt.
//!
//! The folder is checked again, moved aside in one step, emptied of anything that
//! belongs to the person, and only then deleted. A note on disk says how far it got,
//! so a crash or power cut can be finished or undone.
//!
//! For tests, a [`Store`] can be limited to folders below one that holds a file named
//! [`PRACTICE`].

mod busy;
#[cfg(test)]
mod tests;
mod win;

use std::{
    fmt,
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub use busy::Busy;
use diskpier_core::{
    Control, Item, Places, Verdict,
    inside::{self, Kind},
    report, scan, space, verbatim,
};
pub use win::is_administrator;
use win::{Identity, hold, identity, move_new};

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
    /// The label isn't Rebuildable any more. Holds the reasons.
    NotRebuildable(Vec<String>),
    Busy(Busy),
    /// Windows refused to move it, most likely because something has it open.
    Open,
    /// It's on another drive than DiskPier's own folder.
    OtherDrive,
    /// Something went wrong, and the folder is as it was.
    Failed(io::Error),
    /// Something went wrong partway. [`Store::leftovers`] has what is left to do.
    Unfinished(io::Error),
}

impl From<io::Error> for Skip {
    fn from(e: io::Error) -> Self {
        Self::Failed(e)
    }
}

impl fmt::Display for Skip {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NotPractice => write!(f, "Only practice folders can be cleared right now."),
            Self::Gone => write!(f, "It isn't there any more."),
            Self::Moved => write!(f, "The folder changed since you looked at it."),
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
            Self::Busy(Busy::Building) => write!(f, "A build is running."),
            Self::Busy(Busy::JustChanged(p)) => write!(f, "{} changed a moment ago.", p.display()),
            Self::Open => write!(
                f,
                "Something has this folder open, or Windows won't let DiskPier move it."
            ),
            Self::OtherDrive => write!(f, "Folders on this drive can't be cleared yet."),
            Self::Failed(e) => write!(f, "Something went wrong, so nothing was cleared: {e}"),
            Self::Unfinished(e) => write!(f, "Clearing stopped partway: {e}"),
        }
    }
}

/// What would happen, and proof of which folder it was about.
#[derive(Debug)]
pub struct Preview {
    /// Its project name can be wrong, because only this one place was looked at.
    pub item: Item,
    /// Bytes that won't come back, because other folders use the same files.
    pub shared: u64,
    identity: Identity,
    parts: Vec<Part>,
}

/// A folder that is cleared in one go.
#[derive(Debug)]
struct Part {
    path: PathBuf,
    /// `None` if all of it goes.
    kind: Option<Kind>,
    identity: Identity,
}

/// Checks a folder again from scratch. Changes nothing.
pub fn preview(path: &Path, places: &Places) -> Result<Preview, Skip> {
    check(path, places, QUIET)
}

fn check(path: &Path, places: &Places, quiet: Duration) -> Result<Preview, Skip> {
    let before = identity(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Skip::Gone,
        _ => Skip::Failed(e),
    })?;
    let real = fs::canonicalize(verbatim(path))?;
    let same = |a: &Path, b: &Path| a.as_os_str().eq_ignore_ascii_case(b.as_os_str());
    if !same(&real, &verbatim(path)) {
        return Err(Skip::Moved);
    }
    // A build folder's proof is beside it. A download cache is known by its place.
    let look = |top: &Path| -> Result<Option<Item>, Skip> {
        let found = report(&scan(top, &Control::default())?, places);
        Ok(found.items.into_iter().find(|i| same(&i.path, path)))
    };
    let project = path.parent().ok_or(Skip::Moved)?;
    let mut item = look(path)?.filter(|i| i.kind.is_some_and(Kind::is_cache));
    if item.is_none() {
        item = look(project)?;
    }
    let mut item =
        item.ok_or_else(|| Skip::NotRebuildable(vec!["DiskPier doesn't know it.".into()]))?;
    let Some(kind) = item.kind.filter(|_| item.verdict == Verdict::Rebuildable) else {
        return Err(Skip::NotRebuildable(item.why));
    };

    // A cache stays where it is, because what is kept in it may be in use. Only the
    // folders in it that can go are taken out.
    let mut parts = Vec::new();
    if kind.is_cache() {
        let keep = inside::yours(kind, path, project)?;
        for e in inside::list(path)? {
            if e.folder && !keep.contains(&e.path) {
                parts.push(Part {
                    identity: identity(&e.path)?,
                    path: e.path,
                    kind: None,
                });
            }
        }
    } else {
        parts.push(Part {
            path: path.to_owned(),
            kind: Some(kind),
            identity: before,
        });
    }
    let programs = win::running_programs()?;
    #[cfg(test)]
    let programs = tests::only_ours(programs);
    if let Some(busy) = busy::tool(kind, path, &programs) {
        return Err(Skip::Busy(busy));
    }
    let mut shared = 0;
    for part in &parts {
        let around = match kind {
            Kind::Packages | Kind::WebCache | Kind::Gradle | Kind::DotNet => project,
            _ => &part.path,
        };
        if let Some(busy) = busy::busy(&part.path, around, quiet, &programs)? {
            return Err(Skip::Busy(busy));
        }
        // Tools that share files between projects do it with a second name.
        if matches!(kind, Kind::Packages | Kind::Uv) {
            shared += busy::shared(&part.path)?;
        }
    }
    item.bytes = item.bytes.saturating_sub(shared);
    if identity(path)? != before {
        return Err(Skip::Moved);
    }
    Ok(Preview {
        item,
        shared,
        identity: before,
        parts,
    })
}

#[derive(Debug)]
pub struct Cleared {
    /// Bytes the drive gained. Other programs can change this meanwhile.
    pub freed: i64,
    /// Where the person's own things are now.
    pub kept: Vec<PathBuf>,
}

/// DiskPier's own folder for clearing. Only one can be open at a time.
#[derive(Debug)]
pub struct Store {
    folder: PathBuf,
    practice: bool,
    _lock: File,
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
    Deleting,
}

type Hook<'a> = &'a mut dyn FnMut(Step) -> io::Result<()>;

impl Store {
    /// Fails with [`io::ErrorKind::ResourceBusy`] if another DiskPier is open.
    pub fn new(folder: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(folder.join("holding"))?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Self {
                folder,
                practice: false,
                _lock: lock,
            }),
            Err(TryLockError::WouldBlock) => Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "DiskPier is already clearing something",
            )),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
    /// The same, but it refuses every folder that isn't below one holding [`PRACTICE`].
    pub fn practice(folder: PathBuf) -> io::Result<Self> {
        Ok(Self {
            practice: true,
            ..Self::new(folder)?
        })
    }
    fn holding(&self, id: &str) -> PathBuf {
        self.folder.join("holding").join(id)
    }
    fn note(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.note"))
    }

    /// Clears a folder. Any error but [`Skip::Unfinished`] leaves it as it was, except
    /// that a download cache may already have lost some of its parts.
    pub fn clear(&mut self, seen: &Preview, places: &Places) -> Result<Cleared, Skip> {
        self.run(seen, places, QUIET, &mut |_| Ok(()))
    }

    fn run(
        &mut self,
        seen: &Preview,
        places: &Places,
        quiet: Duration,
        at: Hook,
    ) -> Result<Cleared, Skip> {
        let path = &seen.item.path;
        if self.practice && !path.ancestors().skip(1).any(|p| p.join(PRACTICE).is_file()) {
            return Err(Skip::NotPractice);
        }
        let now = check(path, places, quiet)?;
        if now.identity != seen.identity {
            return Err(Skip::Moved);
        }
        if identity(&self.folder)?.drive() != now.identity.drive() {
            return Err(Skip::OtherDrive);
        }
        at(Step::Checked)?;

        let free = space(&self.folder)?.free;
        let mut kept = Vec::new();
        for part in now.parts {
            kept.extend(self.one(part, at)?);
        }
        if now.item.kind.is_some_and(Kind::is_cache) {
            kept = now.item.kept.into_iter().map(|k| k.path).collect();
        }
        let freed = space(&self.folder)?.free as i64 - free as i64;
        Ok(Cleared { freed, kept })
    }

    fn one(&mut self, part: Part, at: Hook) -> Result<Vec<PathBuf>, Skip> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let mut job = Unfinished {
            id: format!("{:x}", time.as_nanos()),
            path: part.path,
            kind: part.kind,
            identity: part.identity,
            deleting: false,
            mine: Vec::new(),
        };
        self.write(&job)?;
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
        let done = at(Step::Moved).and_then(|()| self.complete(&mut job, at));
        done.map_err(|e| {
            if !job.deleting && self.put_back(&job).is_ok() {
                Skip::Failed(e)
            } else {
                Skip::Unfinished(e)
            }
        })
    }

    /// Gives back what belongs to the person, then deletes the rest.
    fn complete(&mut self, job: &mut Unfinished, at: Hook) -> io::Result<Vec<PathBuf>> {
        let held = self.holding(&job.id);
        if identity(&held)? != job.identity {
            return Err(io::Error::other(
                "this isn't the folder that was moved here",
            ));
        }
        if !job.deleting {
            // Looked up now, on the real folder, because nothing can add to it any more.
            if let Some(kind) = job.kind.filter(|_| job.mine.is_empty()) {
                let project = job.path.parent().unwrap_or(&job.path);
                for path in yours(kind, &held, project)? {
                    job.mine.push(
                        path.strip_prefix(&held)
                            .map_err(io::Error::other)?
                            .to_owned(),
                    );
                }
                // On disk before the first move, so none is forgotten after a crash.
                self.write(job)?;
            }
            // From here on, nothing can put a link in the way of what goes back.
            let _held = match job.path.parent().filter(|_| !job.mine.is_empty()) {
                Some(project) => Some(hold_new(project)?),
                None => None,
            };
            for part in &mut job.mine {
                at(Step::Returning)?;
                let (from, to) = (held.join(&*part), job.path.join(&*part));
                // After a crash, some of them are back already.
                if exists(&from) {
                    let to = give_back(&from, &to)?;
                    *part = to
                        .strip_prefix(&job.path)
                        .map_err(io::Error::other)?
                        .to_owned();
                }
            }
            // Without its marker, Cargo's folder wouldn't be recognised next time.
            let tag = (held.join(CARGO_TAG), job.path.join(CARGO_TAG));
            if job.kind == Some(Kind::Cargo)
                && !job.mine.is_empty()
                && exists(&tag.0)
                && !exists(&tag.1)
            {
                let _held = patient(|| hold(&job.path))?;
                patient(|| move_new(&tag.0, &tag.1))?;
            }
            at(Step::Returned)?;
            job.deleting = true;
            if let Err(e) = self.write(job) {
                job.deleting = false;
                return Err(e);
            }
        }
        at(Step::Deleting)?;
        // This never follows links, even if one is swapped in while it runs.
        patient(|| match fs::remove_dir_all(verbatim(&held)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            done => done,
        })?;
        fs::remove_file(self.note(&job.id))?;
        Ok(job.mine.iter().map(|m| job.path.join(m)).collect())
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
                let job = fs::read_to_string(self.note(id))
                    .ok()
                    .and_then(|t| read_note(id, &t));
                match job {
                    Some(job) if held => out.jobs.push(job),
                    // Stopped before the folder was moved, or after it was all deleted.
                    Some(_) => fs::remove_file(self.note(id))?,
                    None => {}
                }
            }
        }
        for folder in inside::list(&self.folder.join("holding"))? {
            if !out.jobs.iter().any(|j| self.holding(&j.id) == folder.path) {
                out.lost.push(folder.path);
            }
        }
        Ok(out)
    }

    pub fn finish(&mut self, mut job: Unfinished) -> io::Result<Vec<PathBuf>> {
        self.complete(&mut job, &mut |_| Ok(()))
    }

    /// Puts the folder back as it was. Fails once deleting has begun.
    pub fn put_back(&mut self, job: &Unfinished) -> io::Result<()> {
        if job.deleting {
            return Err(io::Error::other("some of it is already deleted"));
        }
        let project = job.path.parent().unwrap_or(&job.path);
        let _held = patient(|| hold(project))?;
        merge(&self.holding(&job.id), &job.path)?;
        fs::remove_file(self.note(&job.id))
    }

    /// Written under another name first, so there is never half a note.
    fn write(&self, job: &Unfinished) -> io::Result<()> {
        let text = |p: &Path| {
            p.to_str()
                .map(str::to_owned)
                .ok_or_else(|| io::Error::other("unusual name"))
        };
        let mut lines = vec![
            "diskpier 2".to_owned(),
            if job.deleting { "deleting" } else { "moving" }.to_owned(),
            job.kind.map_or("whole".to_owned(), |k| format!("{k:?}")),
            job.identity.text(),
            text(&job.path)?,
        ];
        for m in &job.mine {
            lines.push(text(m)?);
        }
        lines.push("end".to_owned());
        let draft = self.folder.join(format!("{}.draft", job.id));
        let mut file = File::create(&draft)?;
        file.write_all((lines.join("\n") + "\n").as_bytes())?;
        file.sync_all()?;
        drop(file);
        patient(|| fs::rename(&draft, self.note(&job.id)))
    }
}

const CARGO_TAG: &str = "CACHEDIR.TAG";

fn read_note(id: &str, text: &str) -> Option<Unfinished> {
    let lines: Vec<&str> = text.strip_suffix("\nend\n")?.split('\n').collect();
    let ["diskpier 2", stage, kind, identity, path, mine @ ..] = &lines[..] else {
        return None;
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
    let mine: Vec<PathBuf> = mine.iter().map(PathBuf::from).collect();
    Some(Unfinished {
        id: id.to_owned(),
        path: Some(PathBuf::from(path)).filter(|p| p.is_absolute())?,
        kind,
        identity: Identity::from_text(identity)?,
        deleting: match *stage {
            "deleting" => true,
            "moving" => false,
            _ => return None,
        },
        mine: Some(mine).filter(|m| m.iter().all(|m| plain(m)))?,
    })
}

fn exists(path: &Path) -> bool {
    // An error other than "not found" means something is there.
    !fs::symlink_metadata(verbatim(path)).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// Access denied, sharing, locked, or a folder that isn't empty yet. Virus scanners
/// and search cause these for a moment. So does an open file, for longer.
fn is_brief(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32 | 33 | 145))
}

fn patient<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for wait in [50, 150, 400, 800] {
        match f() {
            Err(e) if is_brief(&e) => thread::sleep(Duration::from_millis(wait)),
            done => return done,
        }
    }
    f()
}

/// Everything in a build folder that has to stay, found on the real folder.
fn yours(kind: Kind, top: &Path, project: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = inside::yours(kind, top, project)?;
    if kind == Kind::Cargo {
        let mut folders = vec![top.to_owned()];
        while let Some(folder) = folders.pop() {
            if out.contains(&folder) || inside::is_build_script_output(&folder) {
                continue;
            }
            for e in inside::list(&folder)? {
                if e.folder {
                    folders.push(e.path);
                } else if inside::is_secret(&e.name) && !out.contains(&e.path) {
                    out.push(e.path);
                }
            }
        }
    }
    Ok(out)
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

/// Moves everything in `from` into `to` without replacing anything.
fn merge(from: &Path, to: &Path) -> io::Result<()> {
    let folder = |p: &Path| fs::symlink_metadata(verbatim(p)).map(|m| m.is_dir());
    match folder(to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return patient(|| move_new(from, to)),
        Err(e) => return Err(e),
        Ok(both) if both && folder(from)? => {}
        Ok(_) => return give_back(from, to).map(drop),
    }
    let _held = patient(|| hold(to))?;
    for e in inside::list(from)? {
        merge(&e.path, &to.join(e.path.file_name().unwrap_or_default()))?;
    }
    fs::remove_dir(verbatim(from))
}

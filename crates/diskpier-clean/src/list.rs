//! Every file and folder that a person agreed to, and the deleting itself.
//!
//! The list is from the preview, and never from what is in the folder later. It's on disk
//! before the first file goes. So even after a crash, DiskPier still knows what may go, and
//! whatever isn't in the list, or isn't what it was, stays.

use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io, iter,
    path::{Path, PathBuf},
    sync::{PoisonError, RwLock},
    vec::IntoIter,
};

use diskpier_core::{
    save::{patient, save},
    verbatim,
};

use crate::{
    plan::Gone,
    win::{self, About},
};

/// Cargo's own marker. It goes back if anything stays.
pub const CARGO_TAG: &str = "CACHEDIR.TAG";

/// The first version had no change times in it, so it's of no use any more.
const HEAD: &[u8] = b"diskpier list 3\n";
/// The one without the numbers of the files.
const OLD: &[u8] = b"diskpier list 2\n";

#[derive(Debug, Default)]
pub struct List {
    /// Sorted once it's complete.
    all: Vec<One>,
}

/// One of them: a number for where it is, one for what it is, one for its last change, the
/// space it takes, and the number of the file on the drive. That one is zero for folders and links.
type One = [u64; 5];

fn number(value: impl Hash) -> u64 {
    let mut out = DefaultHasher::new();
    value.hash(&mut out);
    out.finish()
}

fn place(inside: &Path) -> u64 {
    number(inside.as_os_str())
}

/// Another file has another number here, and so has one that was saved the usual way.
fn what(about: &About) -> u64 {
    // Only what makes something a folder or a link. Programs change the other bits.
    let kind = (about.id, about.created, about.is_folder(), about.is_link());
    // A folder changes with what is in it, and that is checked by itself.
    match is_real_folder(about) {
        true => number(kind),
        false => number((kind, about.written, about.size)),
    }
}

/// This one is another number after any change at all. Programs can restore dates and size.
fn change(about: &About) -> u64 {
    match is_real_folder(about) {
        true => 0,
        false => number((about.id, about.changed, about.entry)),
    }
}

fn is_real_folder(about: &About) -> bool {
    about.is_folder() && !about.is_link()
}

/// For Windows, deleting one name of a file changes the file. So this leads from each change
/// that DiskPier made like that to the one before. Only one clearing runs at a time.
static OWN: RwLock<BTreeMap<u64, u64>> = RwLock::new(BTreeMap::new());

/// Forgets the changes that DiskPier made.
pub fn begin() {
    OWN.write().unwrap_or_else(PoisonError::into_inner).clear();
}

/// Whether nobody but DiskPier changed it since the change `agreed`.
fn is_unchanged(about: &About, agreed: u64) -> bool {
    let own = OWN.read().unwrap_or_else(PoisonError::into_inner);
    let all = iter::successors(Some(change(about)), |last| own.get(last).copied());
    // A file has at most 1024 names, so this always ends.
    all.take(1024).any(|c| c == agreed)
}

/// One name of `before` was just deleted. `near` is anything on the same drive.
fn follow(before: &About, near: &File) {
    // If somebody saves it in this very moment, its dates differ, and the other names stay.
    // Only an edit that restores them just as fast would count as DiskPier's.
    let now = win::look_by_id(near, before.id);
    if let Some(now) = now.ok().filter(|now| what(now) == what(before)) {
        let mut own = OWN.write().unwrap_or_else(PoisonError::into_inner);
        own.insert(change(&now), change(before));
    }
}

/// Stands for a whole list, in any order. It fits in a note on disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Digest {
    count: u64,
    sum: u64,
    /// Cargo's marker by itself, or zero. It can be back already.
    marker: u64,
}

impl Digest {
    pub fn text(&self) -> String {
        format!("{}-{:016x}-{:016x}", self.count, self.sum, self.marker)
    }
    pub fn from_text(text: &str) -> Option<Self> {
        let mut parts = text.split('-');
        let count = parts.next()?.parse().ok()?;
        let mut hex = || {
            let part = parts.next().filter(|p| p.len() == 16)?;
            u64::from_str_radix(part, 16).ok()
        };
        let (sum, marker) = (hex()?, hex()?);
        (parts.next().is_none()).then_some(Self { count, sum, marker })
    }
    /// Whether `there` is what this was made from.
    pub fn fits(&self, there: &Self) -> bool {
        (self.count, self.sum) == (there.count, there.sum)
            && (there.marker == 0 || there.marker == self.marker)
    }
}

impl List {
    pub fn add(&mut self, inside: &Path, about: &About) {
        let (space, id) = match about.is_folder() || about.is_link() {
            true => (0, 0),
            false => (about.space, about.id as u64),
        };
        let one = [place(inside), what(about), change(about), space, id];
        self.all.push(one);
    }
    /// It's only complete after [`List::finish`].
    pub fn join(&mut self, other: &mut Self) {
        self.all.append(&mut other.all);
    }
    pub fn finish(&mut self) {
        self.all.sort_unstable();
    }
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
    pub fn digest(&self) -> Digest {
        let (mut out, marker) = (Digest::default(), place(Path::new(CARGO_TAG)));
        for [place, what, change, ..] in &self.all {
            let state = number((place, what, change));
            if *place == marker {
                out.marker = state;
            } else {
                out.count += 1;
                out.sum = out.sum.wrapping_add(state);
            }
        }
        out
    }
    fn find(&self, place: u64) -> Option<&One> {
        let at = self.all.binary_search_by_key(&place, |one| one[0]);
        at.ok().map(|at| &self.all[at])
    }
    /// Whether nothing is in it that isn't in `seen` too. If so, it gets the changes from
    /// there, because those are the ones that a person agreed to.
    pub fn agree_with(&mut self, seen: &Self) -> bool {
        self.all.iter_mut().all(|one| {
            let same = seen.find(one[0]).filter(|old| old[1] == one[1]);
            same.map(|old| one[2] = old[2]).is_some()
        })
    }
    /// Takes out everything that isn't there any more. Returns whether that was anything, and
    /// what of `there` was never in the list.
    pub fn keep_only(&mut self, there: Vec<PathBuf>) -> (bool, Vec<PathBuf>) {
        let (known, others): (Vec<_>, Vec<_>) =
            (there.into_iter()).partition(|inside| self.find(place(inside)).is_some());
        let fewer = known.len() < self.all.len();
        if fewer {
            let known: HashSet<u64> = known.iter().map(|inside| place(inside)).collect();
            self.all.retain(|one| known.contains(&one[0]));
        }
        (fewer, others)
    }
    /// The space of everything that went already. `there` is what is left, and `near` is
    /// anything on the same drive.
    pub fn freed(&self, there: &[PathBuf], near: &File) -> u64 {
        let there: HashSet<u64> = there.iter().map(|inside| place(inside)).collect();
        let missing = self
            .all
            .iter()
            .filter(|one| one[4] != 0 && !there.contains(&one[0]));
        let missing: BTreeMap<u64, u64> = missing.map(|one| (one[4], one[3])).collect();
        // With a name anywhere on the drive, the file is still there.
        let gone = missing
            .iter()
            .filter(|(id, _)| win::is_gone(near, **id as i64));
        gone.map(|(_, space)| space).sum()
    }

    /// Returns once all of it is on the drive.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        save(file, &file.with_extension("list.draft"), |out| {
            out.write_all(HEAD)?;
            for number in self.all.as_flattened() {
                out.write_all(&number.to_le_bytes())?;
            }
            out.write_all(&number(&self.all).to_le_bytes())
        })
    }
    /// `None` if it's missing or damaged. Another version of Rust may count differently, and
    /// then the last number doesn't fit either.
    pub fn read(file: &Path) -> Option<Self> {
        let raw = fs::read(file).ok()?;
        if let Some(old) = raw.strip_prefix(OLD) {
            let add = |[place, what, change, space]: [u64; 4]| [place, what, change, space, 0];
            let all = whole(old)?.into_iter().map(add).collect();
            return Some(Self { all });
        }
        whole(raw.strip_prefix(HEAD)?).map(|all| Self { all })
    }
}

/// What is in a list after its first line, if the number at the end fits.
fn whole<const N: usize>(raw: &[u8]) -> Option<Vec<[u64; N]>> {
    let (numbers, rest) = raw.as_chunks::<8>();
    let (sum, numbers) = numbers.split_last().filter(|_| rest.is_empty())?;
    let (all, rest) = numbers.as_chunks::<N>();
    let all: Vec<_> = (all.iter())
        .map(|one| one.map(u64::from_le_bytes))
        .collect();
    (rest.is_empty() && number(&all) == u64::from_le_bytes(*sum)).then_some(all)
}

/// A folder whose contents are being deleted. While it's open, nobody can move it away or
/// put a link in its place.
struct Open {
    folder: File,
    inside: PathBuf,
    /// Names, and whether each is a folder and not a link to one.
    next: IntoIter<(OsString, bool)>,
    /// Something in it stays, so it stays too.
    stays: bool,
}

impl Open {
    fn new(held: &Path, inside: PathBuf, folder: File) -> io::Result<Self> {
        let next = fs::read_dir(verbatim(&held.join(&inside)))?;
        let next = next.map(|e| e.and_then(|e| Ok((e.file_name(), e.file_type()?.is_dir()))));
        let mut next = next.collect::<io::Result<Vec<_>>>()?;
        if inside == Path::new("") {
            // The last one, because it goes back if anything else does.
            next.sort_by_key(|(name, _)| name == CARGO_TAG);
        }
        Ok(Self {
            next: next.into_iter(),
            folder,
            inside,
            stays: false,
        })
    }
}

/// Deletes what is in the list and still is what it was, and then every folder that is
/// empty. `top` is `held` itself, opened with [`win::open_to_delete`]. Returns what isn't in
/// the list. `gone` counts what went. `each` comes before each file and folder.
pub fn delete(
    held: &Path,
    top: File,
    list: &List,
    gone: &mut Gone,
    each: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<Vec<PathBuf>> {
    let mut others = Vec::new();
    let mut open = vec![Open::new(held, PathBuf::new(), top)?];
    while let Some(now) = open.last_mut() {
        let Some((name, is_folder)) = now.next.next() else {
            let went = !now.stays && win::delete_folder(&now.folder)?;
            let Some(last) = open.pop().filter(|_| !went) else {
                continue;
            };
            if let Some(above) = open.last_mut() {
                above.stays = true;
                if !last.stays {
                    others.push(last.inside);
                }
            }
            continue;
        };
        let inside = now.inside.join(name);
        let Some([_, agreed, last, ..]) = list.find(place(&inside)) else {
            others.push(inside);
            now.stays = true;
            continue;
        };
        if inside == Path::new(CARGO_TAG) && !others.is_empty() {
            now.stays = true;
            continue;
        }
        each()?;
        let path = held.join(&inside);
        let file = match patient(|| match is_folder {
            true => win::open_to_delete(&path),
            false => win::open_file_to_delete(&path),
        }) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            file => file?,
        };
        // Until it's closed, nobody can write to it. What is open now is what goes, whatever
        // gets this name meanwhile.
        let about = win::about(&file)?;
        // Another name keeps what somebody wrote to it, so only the last one has to wait.
        let is_it = what(&about) == *agreed && (about.names > 1 || is_unchanged(&about, *last));
        if !is_it {
            if !about.is_folder() && !about.is_link() {
                gone.keep(&about);
            }
            others.push(inside);
            now.stays = true;
        } else if is_folder {
            open.push(Open::new(held, inside, file)?);
        } else {
            patient(|| win::delete(&file))?;
            drop(file);
            if !about.is_link() {
                gone.add(&about);
            }
            if about.names > 1 && is_unchanged(&about, *last) {
                follow(&about, &now.folder);
            }
        }
    }
    Ok(others)
}

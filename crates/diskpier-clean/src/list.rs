//! Every file and folder that may be deleted, and the deleting itself.
//!
//! The list is on disk before the first file goes. So after a crash, DiskPier still knows
//! what a person agreed to, and whatever isn't in it stays.

use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    vec::IntoIter,
};

use diskpier_core::save::{patient, save};

use crate::{
    plan::CARGO_TAG,
    win::{self, About, Listed},
};

const HEAD: &[u8] = b"diskpier list 1\n";

#[derive(Debug, Default)]
pub struct List {
    /// For each one, a number for where it is, one for what it is, and the space it takes.
    /// Sorted once it's complete.
    all: Vec<[u64; 3]>,
}

fn number(value: impl Hash) -> u64 {
    let mut out = DefaultHasher::new();
    value.hash(&mut out);
    out.finish()
}

fn place(inside: &Path) -> u64 {
    number(inside.as_os_str())
}

/// The number Windows gave it, its dates and its size. A folder's date and size change with
/// what is in it, and that is checked by itself.
fn state(about: &About) -> u64 {
    let kind = (about.id, about.created, about.is_folder(), about.is_link());
    match about.is_folder() {
        true => number(kind),
        false => number((kind, about.written, about.size)),
    }
}

impl List {
    pub fn add(&mut self, inside: &Path, about: &About) {
        self.all.push([place(inside), state(about), about.space]);
    }
    pub fn finish(&mut self) {
        self.all.sort_unstable();
    }
    fn find(&self, inside: &Path) -> Option<&[u64; 3]> {
        let at = self.all.binary_search_by_key(&place(inside), |one| one[0]);
        at.ok().map(|at| &self.all[at])
    }
    fn has(&self, inside: &Path, about: &About) -> bool {
        self.find(inside).is_some_and(|one| one[1] == state(about))
    }
    /// The space of what was agreed to there, even if it's something else now.
    pub fn space(&self, inside: &Path) -> u64 {
        self.find(inside).map_or(0, |one| one[2])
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
        let (numbers, rest) = raw.strip_prefix(HEAD)?.as_chunks::<8>();
        let (sum, numbers) = numbers.split_last().filter(|_| rest.is_empty())?;
        let (all, rest) = numbers.as_chunks::<3>();
        let all: Vec<_> = (all.iter())
            .map(|one| one.map(u64::from_le_bytes))
            .collect();
        (rest.is_empty() && number(&all) == u64::from_le_bytes(*sum)).then_some(Self { all })
    }
}

/// A folder whose contents are being deleted. While it's open, nobody can move it away or
/// put a link in its place.
struct Open {
    folder: File,
    inside: PathBuf,
    next: IntoIter<Listed>,
    /// Something in it stays, so it stays too.
    stays: bool,
}

impl Open {
    fn new(held: &Path, inside: PathBuf, folder: File) -> io::Result<Self> {
        let mut next = win::list(&held.join(&inside))?;
        if inside == Path::new("") {
            // The last one, because it goes back if anything else does.
            next.sort_by_key(|e| e.name == CARGO_TAG);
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
/// the list. `each` comes before each file and folder.
pub fn delete(
    held: &Path,
    top: File,
    list: &List,
    each: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<Vec<PathBuf>> {
    let mut others = Vec::new();
    let mut open = vec![Open::new(held, PathBuf::new(), top)?];
    while let Some(now) = open.last_mut() {
        let Some(e) = now.next.next() else {
            let empty = !now.stays && win::delete_folder(&now.folder)?;
            open.pop();
            if let Some(above) = open.last_mut().filter(|_| !empty) {
                above.stays = true;
            }
            continue;
        };
        let inside = now.inside.join(&e.name);
        if inside == Path::new(CARGO_TAG) && !others.is_empty() {
            now.stays = true;
            continue;
        }
        if !list.has(&inside, &e.about) {
            others.push(inside);
            now.stays = true;
            continue;
        }
        each()?;
        let file = match patient(|| win::open_to_delete(&held.join(&inside))) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            file => file?,
        };
        // What is open now is what goes, whatever gets this name meanwhile.
        if !win::about(&file)?.is_still(&e.about) {
            others.push(inside);
            now.stays = true;
        } else if e.is_real_folder() {
            open.push(Open::new(held, inside, file)?);
        } else {
            patient(|| win::delete(&file))?;
        }
    }
    Ok(others)
}

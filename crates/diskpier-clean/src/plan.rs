//! Exactly what a person agreed to, file by file, and how much space it holds.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, Metadata},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError, mpsc},
    thread,
};

use diskpier_core::verbatim;

use crate::{
    list::List,
    win::{self, About, Stat},
};

/// Cargo's own marker. It goes back if anything stays, so a note doesn't count on it.
pub const CARGO_TAG: &str = "CACHEDIR.TAG";

/// A number for one file or folder as it is now. It changes with the place, the size and
/// the dates, so nothing that was saved or swapped later passes for it. Another version of
/// Rust may count differently. Then what was interrupted before can only be put back.
fn mark(inside: &Path, about: &About) -> u64 {
    let mut out = DefaultHasher::new();
    // Only what makes something a folder or a link. Programs change the other bits.
    let kind = (about.is_folder(), about.is_link());
    (inside.as_os_str(), about.created, kind).hash(&mut out);
    // A folder's date changes with what is in it, and that is checked by itself.
    if !about.is_folder() {
        (about.size, about.written).hash(&mut out);
    }
    out.finish()
}

/// Stands for all files that go, in any order. It fits in a note on disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Digest {
    count: u64,
    sum: u64,
}

impl Digest {
    fn add(&mut self, mark: u64) {
        self.count += 1;
        self.sum = self.sum.wrapping_add(mark);
    }
    pub fn text(&self) -> String {
        format!("{}-{:016x}", self.count, self.sum)
    }
    pub fn from_text(text: &str) -> Option<Self> {
        let (count, sum) = text.split_once('-')?;
        Some(Self {
            count: count.parse().ok()?,
            sum: u64::from_str_radix(sum, 16)
                .ok()
                .filter(|_| sum.len() == 16)?,
        })
    }
}

/// Everything in one folder that goes. What isn't in it is never deleted.
#[derive(Debug, Default)]
pub struct Plan {
    /// Sorted, once it is complete.
    goes: Vec<u64>,
    /// Relative to the folder.
    pub stays: Vec<PathBuf>,
    pub digest: Digest,
}

impl Plan {
    pub fn add(&mut self, inside: &Path, meta: &Metadata) {
        let mark = mark(inside, &meta.into());
        self.goes.push(mark);
        if inside != Path::new(CARGO_TAG) {
            self.digest.add(mark);
        }
    }
    pub fn finish(&mut self, stays: Vec<PathBuf>) {
        self.goes.sort_unstable();
        self.stays = stays;
    }
    pub fn is_empty(&self) -> bool {
        self.goes.is_empty()
    }
    fn has(&self, mark: u64) -> bool {
        self.goes.binary_search(&mark).is_ok()
    }
    /// Whether nothing goes that wasn't agreed to in `other`.
    pub fn is_within(&self, other: &Self) -> bool {
        self.goes.iter().all(|m| other.has(*m))
    }
}

/// Goes through a folder that was moved aside, except for what stays anyway. Returns
/// what isn't in `plan`, and the digest and the list of the rest.
pub fn compare(
    held: &Path,
    plan: Option<&Plan>,
    stays: &[PathBuf],
) -> io::Result<(Vec<PathBuf>, Digest, List)> {
    let stays: HashSet<&Path> = stays.iter().map(PathBuf::as_path).collect();
    let (mut others, mut digest, mut list) = (Vec::new(), Digest::default(), List::default());
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for e in win::list(&held.join(&folder))? {
            let inside = folder.join(&e.name);
            if stays.contains(&*inside) {
                continue;
            }
            let mark = mark(&inside, &e.about);
            if plan.is_some_and(|p| !p.has(mark)) {
                others.push(inside);
                continue;
            }
            if inside != Path::new(CARGO_TAG) {
                digest.add(mark);
            }
            list.add(&inside, &e.about);
            if e.is_real_folder() {
                folders.push(inside);
            }
        }
    }
    list.finish();
    Ok((others, digest, list))
}

/// How much space files hold. Windows can give one file several names, and its space
/// only comes back when the last of them is gone.
#[derive(Debug, Default, Clone)]
pub struct Space {
    /// Space and size of the files with one name.
    single: (u64, u64),
    /// By drive and number: how many names were found, and what Windows says about it.
    linked: HashMap<(u64, i64), (u32, Stat)>,
}

impl Space {
    fn add(&mut self, drive: u64, stat: &Stat) {
        if stat.names < 2 {
            self.single.0 += stat.space;
            self.single.1 += stat.size;
        } else {
            self.linked.entry((drive, stat.id)).or_insert((0, *stat)).0 += 1;
        }
    }
    pub fn join(&mut self, other: &Self) {
        self.single.0 += other.single.0;
        self.single.1 += other.single.1;
        for (id, (here, stat)) in &other.linked {
            self.linked.entry(*id).or_insert((0, *stat)).0 += here;
        }
    }
    /// Takes out a file that wasn't deleted after all.
    pub fn leave(&mut self, space: u64) {
        self.single.0 = self.single.0.saturating_sub(space);
        self.single.1 = self.single.1.saturating_sub(space);
    }
    /// What should come back, and what doesn't because of names elsewhere.
    pub fn split(&self) -> (u64, u64) {
        let (mut back, mut shared) = (self.single.0, 0);
        for (here, stat) in self.linked.values() {
            *(if *here >= stat.names {
                &mut back
            } else {
                &mut shared
            }) += stat.space;
        }
        (back, shared)
    }
    /// What comes back if these files go after the ones in `gone`. A file with a name in both
    /// counts here.
    pub fn after(&self, gone: &Self) -> u64 {
        let mut both = gone.clone();
        both.join(self);
        both.split().0 - gone.split().0
    }
    /// What the files add up to, each counted once. This is their size, not their space.
    pub fn size(&self) -> u64 {
        let linked: u64 = self.linked.values().map(|(_, stat)| stat.size).sum();
        self.single.1 + linked
    }
}

/// What a folder that was moved aside holds now.
pub fn count(drive: u64, held: &Path) -> io::Result<Space> {
    let (read, spaces) = while_reading(drive, |asking| -> io::Result<()> {
        let mut folders = vec![held.to_owned()];
        while let Some(folder) = folders.pop() {
            for e in fs::read_dir(verbatim(&folder))? {
                let (e, path) = e.map(|e| (e.file_type(), folder.join(e.file_name())))?;
                match e? {
                    kind if kind.is_symlink() => {}
                    kind if kind.is_dir() => folders.push(path),
                    _ => asking.about(&path),
                }
            }
        }
        Ok(())
    });
    read?;
    Ok(spaces?.into_values().next().unwrap_or_default())
}

/// Asks Windows about files on a few threads while the folders are still being read.
/// It tells how many names a file has only when asked about that one file.
pub struct Asking {
    send: mpsc::SyncSender<(usize, Vec<PathBuf>)>,
    next: Vec<PathBuf>,
    part: usize,
}

impl Asking {
    pub fn about(&mut self, path: &Path) {
        self.next.push(path.to_owned());
        if self.next.len() == 256 {
            self.flush();
        }
    }
    /// What comes next belongs to another part. Returns its number.
    pub fn next_part(&mut self) -> usize {
        self.flush();
        self.part += 1;
        self.part
    }
    fn flush(&mut self) {
        // It only fails if the threads are gone, and then `while_reading` panics.
        let _ = (self.send).send((self.part, std::mem::take(&mut self.next)));
    }
}

/// Also returns the space of each part, by its number.
pub fn while_reading<T>(
    drive: u64,
    read: impl FnOnce(&mut Asking) -> T,
) -> (T, io::Result<HashMap<usize, Space>>) {
    let (send, receive) = mpsc::sync_channel::<(usize, Vec<PathBuf>)>(64);
    let receive = Mutex::new(receive);
    let work = || -> io::Result<HashMap<usize, Space>> {
        let (mut out, mut failed) = (HashMap::new(), None);
        loop {
            let next = receive
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .recv();
            let Ok((part, paths)) = next else { break };
            let out: &mut Space = out.entry(part).or_default();
            for path in paths {
                match win::stat(&path) {
                    Ok(stat) => out.add(drive, &stat),
                    Err(e) => failed = Some(e),
                }
            }
        }
        failed.map_or(Ok(out), Err)
    };
    thread::scope(|s| {
        let threads = [0; 4].map(|_| s.spawn(work));
        let mut asking = Asking {
            send,
            next: Vec::new(),
            part: 0,
        };
        let out = read(&mut asking);
        asking.flush();
        drop(asking);
        let mut all = Ok(HashMap::new());
        for t in threads {
            let one = t.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            all = match (all, one) {
                (Ok(mut all), Ok(one)) => {
                    for (part, space) in one {
                        let sum: &mut Space = all.entry(part).or_default();
                        sum.join(&space);
                    }
                    Ok(all)
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            };
        }
        (out, all)
    })
}

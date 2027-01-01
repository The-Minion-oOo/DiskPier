//! Exactly what a person agreed to, file by file, and how much space it holds.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
};

use diskpier_core::verbatim;

use crate::{
    list::List,
    win::{self, About},
};

/// Everything in one folder that goes. What isn't in it is never deleted.
#[derive(Debug, Default)]
pub struct Plan {
    pub goes: List,
    /// Relative to the folder.
    pub stays: Vec<PathBuf>,
}

/// Everything in a folder that was moved aside, except for what stays anyway. A folder comes
/// before what is in it.
pub fn walk(held: &Path, stays: &[PathBuf], each: &mut dyn FnMut(PathBuf)) -> io::Result<()> {
    let stays: HashSet<&Path> = stays.iter().map(PathBuf::as_path).collect();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for e in fs::read_dir(verbatim(&held.join(&folder)))? {
            let (kind, inside) = e.map(|e| (e.file_type(), folder.join(e.file_name())))?;
            if stays.contains(&*inside) {
                continue;
            }
            if kind?.is_dir() {
                folders.push(inside.clone());
            }
            each(inside);
        }
    }
    Ok(())
}

/// Everything that a folder holds now, except for what stays anyway.
pub fn contents(drive: u64, held: &Path, stays: &[PathBuf]) -> io::Result<(List, Space)> {
    let (read, all) = while_reading(drive, |asking| {
        asking.next_part(held);
        walk(held, stays, &mut |inside| asking.about(inside))
    });
    read?;
    Ok(all?.pop().unwrap_or_default())
}

/// How much space files hold. Windows can give one file several names, and its space
/// only comes back when the last of them is gone.
#[derive(Debug, Default, Clone)]
pub struct Space {
    /// Space and size of the files with one name.
    single: (u64, u64),
    /// By drive and number: how many names were found, and what Windows says about it.
    linked: HashMap<(u64, i64), (u32, Linked)>,
}

/// A file with several names.
#[derive(Debug, Clone, Copy)]
struct Linked {
    names: u32,
    space: u64,
    size: u64,
}

impl Space {
    fn add(&mut self, drive: u64, about: &About) {
        let About {
            names, space, size, ..
        } = *about;
        if names < 2 {
            self.single.0 += space;
            self.single.1 += size;
        } else {
            let one = Linked { names, space, size };
            (self.linked.entry((drive, about.id)).or_insert((0, one))).0 += 1;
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

/// Asks Windows about everything on a few threads while the folders are still being read.
/// What it lists for a whole folder can be behind, and has no change times.
pub struct Asking {
    send: mpsc::SyncSender<Batch>,
    next: Batch,
}

/// The number of a part, where it is, and things in it.
type Batch = (usize, Arc<Path>, Vec<PathBuf>);

impl Asking {
    pub fn about(&mut self, inside: PathBuf) {
        self.next.2.push(inside);
        if self.next.2.len() == 256 {
            self.flush();
        }
    }
    /// What comes next is in `top`.
    pub fn next_part(&mut self, top: &Path) {
        self.flush();
        (self.next.0, self.next.1) = (self.next.0 + 1, top.into());
    }
    fn flush(&mut self) {
        let (part, top, all) = &mut self.next;
        // It only fails if the threads are gone, and then `while_reading` panics.
        let _ = (self.send).send((*part, Arc::clone(top), std::mem::take(all)));
    }
}

/// Also returns what is in each part, in the order of [`Asking::next_part`].
pub fn while_reading<T>(
    drive: u64,
    read: impl FnOnce(&mut Asking) -> T,
) -> (T, io::Result<Vec<(List, Space)>>) {
    let (send, receive) = mpsc::sync_channel::<Batch>(64);
    let (receive, all) = (Mutex::new(receive), Mutex::new(Ok(Vec::new())));
    let work = || {
        loop {
            let next = (receive.lock().unwrap_or_else(PoisonError::into_inner)).recv();
            let Ok((part, top, inside)) = next else { break };
            let (mut list, mut space) = (List::default(), Space::default());
            let done = inside.iter().try_for_each(|inside| {
                let about = win::look(&top.join(inside))?;
                list.add(inside, &about);
                if !about.is_folder() && !about.is_link() {
                    space.add(drive, &about);
                }
                Ok(())
            });
            let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
            match (&mut *all, done) {
                // The first one is before any part, and nothing is in it.
                (Ok(all), Ok(())) if part > 0 => {
                    if all.len() < part {
                        all.resize_with(part, <(List, Space)>::default);
                    }
                    all[part - 1].0.join(&mut list);
                    all[part - 1].1.join(&space);
                }
                (Ok(_), Err(e)) => *all = Err(e),
                _ => {}
            }
        }
    };
    let out = thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(work);
        }
        let mut asking = Asking {
            send,
            next: (0, Path::new("").into(), Vec::new()),
        };
        let out = read(&mut asking);
        asking.flush();
        out
    });
    let mut all = all.into_inner().unwrap_or_else(PoisonError::into_inner);
    if let Ok(all) = &mut all {
        all.iter_mut().for_each(|(list, _)| list.finish());
    }
    (out, all)
}

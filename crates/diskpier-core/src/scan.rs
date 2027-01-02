use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{marks, win};

const DIRECTORY: u32 = 0x10;
const REPARSE_POINT: u32 = 0x400;
/// Set in the tag of links and junctions, but not of cloud folders.
const NAME_SURROGATE: u32 = 0x2000_0000;
/// The file's contents are wholly or partly in the cloud.
const CLOUD: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
/// Very small files live inside the file table and use no space of their own.
const TINY: u64 = 1024;
/// How far back file dates are kept: 26 weeks.
pub const DAYS: usize = 182;

/// One folder. Index 0 of [`Scan::folders`] is the scanned folder itself.
#[derive(Debug)]
pub struct Folder {
    /// For display. Names Windows allows but Unicode doesn't are approximated.
    pub name: Box<str>,
    /// Index of the folder that holds this one. The first folder points at itself.
    pub parent: u32,
    /// Bytes on disk of the files directly inside.
    pub own: u64,
    /// Bytes on disk including every folder below.
    pub total: u64,
    /// Files directly inside.
    pub files: u32,
    /// Windows refused to list this folder, so its size is unknown.
    pub unreadable: bool,
    /// Bytes by age of the files directly inside: (days since created, bytes).
    pub recent: Box<[(u8, u64)]>,
    /// Which telling files are directly inside. See [`crate::marks`].
    pub marks: u16,
}

#[derive(Debug)]
pub struct Scan {
    /// Parents always come before their children.
    pub folders: Vec<Folder>,
    pub files: u64,
    /// Links and junctions that were left alone.
    pub links: u64,
    /// Files kept wholly or partly in the cloud.
    pub cloud_files: u64,
    /// Bytes that would have been counted again because a file has several names.
    pub repeated: u64,
    /// Serial number of the drive.
    pub volume: u32,
    /// When the scan started, in seconds since 1970.
    pub at: i64,
    pub time: Duration,
}

impl Scan {
    /// Full path of a folder, for display.
    pub fn path(&self, index: usize) -> String {
        let mut parts = vec![&*self.folders[index].name];
        let mut at = index;
        while at != 0 {
            at = self.folders[at].parent as usize;
            parts.push(&self.folders[at].name);
        }
        let mut path = String::new();
        for part in parts.iter().rev() {
            if !path.is_empty() && !path.ends_with('\\') {
                path.push('\\');
            }
            path.push_str(part);
        }
        path
    }
}

/// Lets another thread watch a scan and stop it.
#[derive(Debug, Default)]
pub struct Control {
    stop: AtomicBool,
    folders: AtomicU64,
    /// How many folders to read at once. `None` lets the PC decide.
    threads: Option<usize>,
}

impl Control {
    /// For scans that run beside others.
    pub fn with_threads(threads: usize) -> Self {
        Self {
            threads: Some(threads.max(1)),
            ..Self::default()
        }
    }
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
    /// Folders read so far.
    pub fn progress(&self) -> u64 {
        self.folders.load(Relaxed)
    }
}

/// File IDs are already well spread, so mixing them once is enough.
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0 ^ n)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(29);
    }
}

/// By the file's number in the NTFS file table, which fits in 32 bits.
type Owners = HashMap<u32, u32, BuildHasherDefault<IdHasher>>;

struct Repeat {
    id: u32,
    age: Option<u8>,
    folder: u32,
    bytes: u64,
}

struct Job {
    folder: u32,
    path: Vec<u16>,
}

#[derive(Default)]
struct State {
    folders: Vec<Folder>,
    jobs: Vec<Job>,
    busy: usize,
    repeats: Vec<Repeat>,
    files: u64,
    links: u64,
    cloud_files: u64,
}

/// What one worker learned about one folder.
#[derive(Default)]
struct Found {
    own: u64,
    files: u32,
    links: u64,
    cloud_files: u64,
    unreadable: bool,
    recent: Box<[(u8, u64)]>,
    marks: u16,
    children: Vec<(Box<str>, Vec<u16>)>,
    repeats: Vec<Repeat>,
}

struct Shared<'a> {
    state: Mutex<State>,
    wake: Condvar,
    owners: Vec<Mutex<Owners>>,
    control: &'a Control,
    /// When each recent day began here, newest first.
    midnights: Vec<i64>,
    /// Only NTFS promises that two files never share a number.
    ntfs: bool,
    /// The only folder to read in the first one, in lower case.
    only: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads every folder under `root` without following links or leaving the drive.
/// A stopped scan returns [`io::ErrorKind::Interrupted`], never half a result.
pub fn scan(root: &Path, control: &Control) -> io::Result<Scan> {
    read_all(root, None, control)
}

/// Reads one folder, and only the files beside it in the folder that holds it.
pub(crate) fn scan_one(path: &Path, control: &Control) -> io::Result<Scan> {
    let (Some(up), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not in a folder",
        ));
    };
    read_all(up, Some(name.to_string_lossy().to_lowercase()), control)
}

fn read_all(root: &Path, only: Option<String>, control: &Control) -> io::Result<Scan> {
    let started = Instant::now();
    let real = std::fs::canonicalize(root)?;
    if !real.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotADirectory, "not a folder"));
    }
    let name = real.to_string_lossy();
    let name = name.strip_prefix(r"\\?\").unwrap_or(&name);
    let mut state = State {
        busy: 0,
        ..State::default()
    };
    state.folders.push(folder(name.into(), 0));
    state.jobs.push(Job {
        folder: 0,
        path: real.as_os_str().encode_wide().collect(),
    });

    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (volume, ntfs) = win::volume(&real)?;
    let shared = Shared {
        midnights: win::midnights(DAYS),
        ntfs,
        only,
        state: Mutex::new(state),
        wake: Condvar::new(),
        owners: (0..64).map(|_| Mutex::default()).collect(),
        control,
    };
    let cores = thread::available_parallelism().map_or(4, usize::from);
    thread::scope(|s| {
        for _ in 0..control
            .threads
            .unwrap_or(cores.saturating_sub(2).clamp(2, 10))
        {
            s.spawn(|| work(&shared));
        }
    });
    if control.stop.load(Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "scan stopped"));
    }

    let state = shared
        .state
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let mut scan = Scan {
        folders: state.folders,
        files: state.files,
        links: state.links,
        cloud_files: state.cloud_files,
        repeated: state.repeats.iter().map(|r| r.bytes).sum(),
        volume,
        at,
        time: Duration::ZERO,
    };
    if scan.folders[0].unreadable {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "can't read that folder",
        ));
    }
    settle_repeats(&mut scan, state.repeats, &shared.owners);
    for i in (0..scan.folders.len()).rev() {
        scan.folders[i].total += scan.folders[i].own;
        let (total, parent) = (scan.folders[i].total, scan.folders[i].parent as usize);
        if i != 0 {
            scan.folders[parent].total += total;
        }
    }
    scan.time = started.elapsed();
    Ok(scan)
}

fn folder(name: Box<str>, parent: u32) -> Folder {
    Folder {
        name,
        parent,
        own: 0,
        total: 0,
        files: 0,
        unreadable: false,
        recent: Box::default(),
        marks: 0,
    }
}

/// A file with several names counts once, in the folder whose path sorts first.
/// Threads finish in a different order each time, so without this a folder could
/// seem to grow or shrink between two scans when nothing changed.
fn settle_repeats(scan: &mut Scan, mut repeats: Vec<Repeat>, owners: &[Mutex<Owners>]) {
    repeats.sort_unstable_by_key(|r| r.id);
    let mut paths: HashMap<u32, String> = HashMap::new();
    for group in repeats.chunk_by(|a, b| a.id == b.id) {
        let (id, bytes) = (group[0].id, group[0].bytes);
        let Some(first) = lock(&owners[shard(id)]).get(&id).copied() else {
            continue;
        };
        for f in group.iter().map(|r| r.folder).chain([first]) {
            paths.entry(f).or_insert_with(|| scan.path(f as usize));
        }
        let best = group
            .iter()
            .map(|r| r.folder)
            .chain([first])
            .min_by_key(|f| &paths[f]);
        if let Some(best) = best.filter(|b| *b != first) {
            let own = &mut scan.folders[first as usize].own;
            let moved = bytes.min(*own);
            *own -= moved;
            scan.folders[best as usize].own += moved;
            if let Some(age) = group[0].age {
                let old = &mut scan.folders[first as usize].recent;
                if let Some(day) = old.iter_mut().find(|d| d.0 == age) {
                    day.1 = day.1.saturating_sub(moved);
                }
                let mut new = scan.folders[best as usize].recent.to_vec();
                match new.iter_mut().find(|d| d.0 == age) {
                    Some(day) => day.1 += moved,
                    None => new.push((age, moved)),
                }
                scan.folders[best as usize].recent = new.into();
            }
        }
    }
}

fn shard(id: u32) -> usize {
    (id % 64) as usize
}

fn work(shared: &Shared) {
    win::lower_thread_priority();
    let mut buffer = vec![0u64; 8 * 1024];
    let mut done: Option<(u32, Found)> = None;
    loop {
        let mut state = lock(&shared.state);
        if let Some((at, found)) = done.take() {
            finish(&mut state, at, found);
            shared.control.folders.fetch_add(1, Relaxed);
            shared.wake.notify_all();
        }
        let job = loop {
            if shared.control.stop.load(Relaxed) {
                shared.wake.notify_all();
                return;
            }
            if let Some(job) = state.jobs.pop() {
                state.busy += 1;
                break job;
            }
            if state.busy == 0 {
                return;
            }
            // The timeout only matters if a stop request arrives while every worker waits.
            state = shared
                .wake
                .wait_timeout(state, Duration::from_millis(100))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        };
        drop(state);
        done = Some((job.folder, read(shared, job, &mut buffer)));
    }
}

fn finish(state: &mut State, at: u32, found: Found) {
    let f = &mut state.folders[at as usize];
    f.own = found.own;
    f.files = found.files;
    f.unreadable = found.unreadable;
    f.recent = found.recent;
    f.marks = found.marks;
    state.files += u64::from(found.files);
    state.links += found.links;
    state.cloud_files += found.cloud_files;
    state.repeats.extend(found.repeats);
    for (name, path) in found.children {
        let index = u32::try_from(state.folders.len()).expect("fewer than 4 billion folders");
        state.folders.push(folder(name, at));
        state.jobs.push(Job {
            folder: index,
            path,
        });
    }
    state.busy -= 1;
}

fn read(shared: &Shared, job: Job, buffer: &mut [u64]) -> Found {
    let mut ages = [0u64; DAYS];
    let mut found = Found::default();
    let mut base = job.path;
    let mut zero_ended = base.clone();
    zero_ended.push(0);
    if base.last() != Some(&92) {
        base.push(92);
    }
    let result = win::list(&zero_ended, buffer, &mut |e| {
        // A link named `.git` still means this is a Git project.
        found.marks |= marks::of_folder(e.name);
        if e.attributes & REPARSE_POINT != 0 && e.reparse_tag & NAME_SURROGATE != 0 {
            found.links += 1;
            return;
        }
        let full = |end: &[u16]| [&base[..], e.name, end].concat();
        if e.attributes & DIRECTORY != 0 {
            let name = String::from_utf16_lossy(e.name);
            let skip = (shared.only.as_ref()).is_some_and(|o| name.to_lowercase() != *o);
            if job.folder != 0 || !skip {
                found.children.push((name.into(), full(&[])));
            }
            return;
        }
        found.marks |= marks::of_file(e.name);
        found.files += 1;
        let cloud = e.attributes & CLOUD != 0;
        if cloud {
            found.marks |= marks::CLOUD;
        }
        found.cloud_files += u64::from(cloud);
        // Windows lists some compressed program files as using no space at all.
        let bytes = if e.allocated == 0 && e.size >= TINY && !cloud {
            win::size_on_disk(&full(&[0])).unwrap_or(0)
        } else {
            e.allocated
        };
        if bytes == 0 {
            return;
        }
        // A clock that ran fast can date a file in the future. That counts as today.
        let days = shared.midnights.partition_point(|start| *start > e.created);
        let age = (days < DAYS).then_some(days as u8);
        let id = e.id as u32;
        if shared.ntfs && id != 0 {
            use std::collections::hash_map::Entry::{Occupied, Vacant};
            match lock(&shared.owners[shard(id)]).entry(id) {
                Occupied(_) => {
                    found.repeats.push(Repeat {
                        id,
                        age,
                        folder: job.folder,
                        bytes,
                    });
                    return;
                }
                Vacant(v) => v.insert(job.folder),
            };
        }
        found.own += bytes;
        if let Some(age) = age {
            ages[usize::from(age)] += bytes;
        }
    });
    found.recent = ages
        .iter()
        .enumerate()
        .filter(|(_, b)| **b > 0)
        .map(|(d, b)| (d as u8, *b))
        .collect();
    if result.is_err() {
        found.unreadable = true;
        found.marks |= marks::UNREADABLE;
    }
    found
}

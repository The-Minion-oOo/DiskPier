//! One small file per scan, so the next scan can say what grew.
//!
//! This is the only module that writes or deletes. It touches nothing but files
//! named like `C-1A2B3C4D-1798597200.dph` in the folder it is given.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use crate::{Report, Scan, label::Tree, win::local_offset};

/// Folders smaller than this are added to the folder above them.
const SMALL: u64 = 1 << 20;
const MAGIC: &[u8] = b"DPH1";
/// Far above any real history file, so a damaged one can't use up memory.
const LIMIT: usize = 512 << 20;
const DAY: i64 = 86_400;

#[derive(Debug, PartialEq)]
pub struct Snapshot {
    pub at: i64,
    /// (parent, name, bytes directly inside). Parents come first.
    pub folders: Vec<(u32, Box<str>, u64)>,
}

impl Snapshot {
    pub fn new(scan: &Scan, report: &Report) -> Self {
        // Keep big folders, and small ones that count for someone else than the folder
        // above them. Every folder above a kept one is needed to find it again.
        let mut keep = vec![false; scan.folders.len()];
        for (i, f) in scan.folders.iter().enumerate().rev() {
            let parent = f.parent as usize;
            keep[i] |= i == 0 || f.total >= SMALL || report.cause[i] != report.cause[parent];
            keep[parent] |= keep[i];
        }
        let mut index = vec![0u32; scan.folders.len()];
        let mut folders: Vec<(u32, Box<str>, u64)> = Vec::new();
        for (i, f) in scan.folders.iter().enumerate() {
            let parent = index[f.parent as usize];
            if keep[i] {
                index[i] = folders.len() as u32;
                folders.push((parent, f.name.clone(), f.own));
            } else {
                index[i] = parent;
                folders[parent as usize].2 += f.own;
            }
        }
        Self {
            at: scan.at,
            folders,
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(self.at.to_le_bytes());
        put(&mut out, self.folders.len() as u64);
        for (parent, name, own) in &self.folders {
            put(&mut out, u64::from(*parent));
            put(&mut out, name.len() as u64);
            out.extend(name.as_bytes());
            put(&mut out, *own);
        }
        miniz_oxide::deflate::compress_to_vec_zlib(&out, 6)
    }

    fn decode(packed: &[u8]) -> Option<Self> {
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, LIMIT).ok()?;
        let mut rest = raw.strip_prefix(MAGIC)?;
        let at = i64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?);
        let count = usize::try_from(get(&mut rest)?).ok()?;
        let mut folders = Vec::new();
        for i in 0..count {
            let parent = u32::try_from(get(&mut rest)?).ok()?;
            if parent as usize >= i.max(1) {
                return None;
            }
            let length = usize::try_from(get(&mut rest)?).ok()?;
            let name = std::str::from_utf8(take(&mut rest, length)?).ok()?.into();
            folders.push((parent, name, get(&mut rest)?));
        }
        (rest.is_empty() && !folders.is_empty()).then_some(Self { at, folders })
    }
}

fn put(out: &mut Vec<u8>, mut n: u64) {
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = rest.split_at_checked(n)?;
    *rest = tail;
    Some(head)
}

fn get(rest: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = take(rest, 1)?[0];
        n |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Some(n);
        }
    }
    None
}

/// What a scan's history files start with. Two USB drives can share a letter, so
/// the drive's serial number is part of it.
pub fn volume(drive: char, scan: &Scan) -> String {
    format!("{}-{:08X}", drive.to_ascii_uppercase(), scan.volume)
}

/// Saves a snapshot. It is written under another name first, so a crash can't
/// leave half a file behind under the real one.
pub fn save(folder: &Path, volume: &str, snapshot: &Snapshot) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let path = folder.join(format!("{volume}-{}.dph", snapshot.at));
    let draft = path.with_extension("tmp");
    fs::write(&draft, snapshot.encode())?;
    fs::rename(&draft, &path)?;
    Ok(path)
}

/// `None` if the file is missing or damaged.
pub fn load(folder: &Path, volume: &str, at: i64) -> Option<Snapshot> {
    let path = folder.join(format!("{volume}-{at}.dph"));
    Snapshot::decode(&fs::read(path).ok()?).filter(|s| s.at == at)
}

/// Times of the saved scans of one drive, oldest first.
pub fn times(folder: &Path, volume: &str) -> Vec<i64> {
    let mut times: Vec<i64> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().into_string().ok()?;
            let digits = name
                .strip_prefix(volume)?
                .strip_prefix('-')?
                .strip_suffix(".dph")?;
            digits
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| digits.parse().ok())?
        })
        .collect();
    times.sort_unstable();
    times
}

/// Keeps every scan for two days, one a day for 30 days and one a week for 26
/// weeks. Returns how many old ones were removed.
pub fn prune(folder: &Path, volume: &str, now: i64, offset: i64) -> usize {
    let times = times(folder, volume);
    let mut seen = HashSet::new();
    let mut removed = 0;
    for (newer, at) in times.iter().rev().enumerate() {
        let age = now - at;
        let day = (at + offset).div_euclid(DAY);
        let keep = if newer < 2 || age < 2 * DAY {
            true
        } else if age < 30 * DAY {
            seen.insert((1, day))
        } else {
            age < 27 * 7 * DAY && seen.insert((7, day.div_euclid(7)))
        };
        if !keep {
            let path = folder.join(format!("{volume}-{at}.dph"));
            removed += usize::from(fs::remove_file(path).is_ok());
        }
    }
    removed
}

/// The saved scan to compare with for "since `start`": the last one before it.
pub fn before(times: &[i64], start: i64) -> Option<i64> {
    times.iter().rev().find(|t| **t <= start).copied()
}

/// What each cause gained or lost over some time.
#[derive(Debug)]
pub struct Period {
    pub grown: Vec<i64>,
    /// When the scan it is compared with was made. `None` means there was none that
    /// old, so this is what was added, going by file dates.
    pub since: Option<i64>,
}

/// Growth today, since the last scan, this week and in the last `own` days. There is
/// nothing to say about the last scan if this is the first.
pub fn periods(
    scan: &Scan,
    report: &Report,
    folder: &Path,
    volume: &str,
    own: u8,
) -> [Option<Period>; 4] {
    let times = times(folder, volume);
    let offset = local_offset();
    let midnight = (scan.at + offset).div_euclid(DAY) * DAY - offset;
    let mut last: Option<(i64, Vec<i64>)> = None;
    [
        (midnight, Some(1)),
        (scan.at - 1, None),
        (scan.at - 7 * DAY, Some(7)),
        (scan.at - i64::from(own) * DAY, Some(own)),
    ]
    .map(|(start, days)| {
        if let Some(at) = before(&times, start) {
            if last.as_ref().is_none_or(|l| l.0 != at) {
                last = load(folder, volume, at).map(|old| (at, growth(scan, report, &old)));
            }
            if let Some((at, grown)) = &last {
                return Some(Period {
                    grown: grown.clone(),
                    since: Some(*at),
                });
            }
        }
        Some(Period {
            grown: dated(scan, report, days?),
            since: None,
        })
    })
}

/// Bytes added by each cause in the last `days` days, going by file dates.
fn dated(scan: &Scan, report: &Report, days: u8) -> Vec<i64> {
    let mut out = vec![0; report.causes.len()];
    for (f, cause) in scan.folders.iter().zip(&report.cause) {
        let bytes: u64 = f.recent.iter().filter(|d| d.0 < days).map(|d| d.1).sum();
        out[*cause as usize] += bytes as i64;
    }
    out
}

/// Bytes each cause gained or lost since an older scan of the same drive.
pub fn growth(scan: &Scan, report: &Report, old: &Snapshot) -> Vec<i64> {
    let mut grown: Vec<i64> = vec![0; report.causes.len()];
    for (i, f) in scan.folders.iter().enumerate() {
        grown[report.cause[i] as usize] += f.own as i64;
    }
    let here = Tree::new(scan.folders.iter().map(|f| f.parent));
    let then = Tree::new(old.folders.iter().map(|f| f.0));
    // For each old folder: the same folder now or its nearest surviving parent,
    // whether it still exists, and whether it can be read.
    let mut now = vec![(0u32, true, true); old.folders.len()];
    for (i, (_, _, own)) in old.folders.iter().enumerate() {
        let (at, exists, readable) = now[i];
        let mut names: HashMap<&str, u32> = HashMap::new();
        if exists && then.children(i as u32).next().is_some() {
            names = here
                .children(at)
                .map(|f| (&*scan.folders[f as usize].name, f))
                .collect();
        }
        for child in then.children(i as u32) {
            now[child as usize] = match names.get(&*old.folders[child as usize].1) {
                Some(f) => (*f, true, readable && !scan.folders[*f as usize].unreadable),
                None => (at, false, readable),
            };
        }
        // A folder that Windows hides this time didn't shrink.
        if readable {
            grown[report.cause[at as usize] as usize] -= *own as i64;
        }
    }
    grown
}

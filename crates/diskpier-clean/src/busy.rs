//! Whether something is using a folder right now.

use std::{
    collections::HashMap,
    fs::{self, OpenOptions, TryLockError},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use diskpier_core::verbatim;

use crate::win;

const READ_ONLY: u32 = 1;
const SHARING_VIOLATION: i32 = 32;
const DAY: Duration = Duration::from_secs(86_400);

#[derive(Debug, PartialEq)]
pub enum Busy {
    /// A program inside is running, or one of its parts is loaded.
    Running(PathBuf),
    /// A program that reads its files as it goes, such as Node, works in this project.
    Working { program: PathBuf, folder: PathBuf },
    /// A build holds its lock.
    Building,
    /// Something inside changed a moment ago.
    JustChanged(PathBuf),
}

/// Programs that load more of their files while they run, without keeping them open.
const RUNTIMES: [&str; 9] = [
    "node", "bun", "deno", "python", "pythonw", "python3", "electron", "ruby", "php",
];

/// Whether `text` mentions `folder` or something in it. Both are in lower case.
fn mentions(text: &str, folder: &str) -> bool {
    text.match_indices(folder).any(|(at, _)| {
        !text[at + folder.len()..].starts_with(|c: char| c.is_alphanumeric() || "-_. ".contains(c))
    })
}

/// Looks at everything inside without changing it. Links are not followed.
/// `project` is the folder whose programs may need `path`.
pub fn busy(path: &Path, project: &Path, quiet: Duration) -> io::Result<Option<Busy>> {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    let (top, around) = (lower(path), lower(project));
    for program in win::running_programs()? {
        let file = lower(&program.file);
        if file
            .strip_prefix(&*top)
            .is_some_and(|r| r.starts_with('\\'))
        {
            return Ok(Some(Busy::Running(program.file)));
        }
        let command = program
            .command
            .unwrap_or_default()
            .to_lowercase()
            .replace('/', "\\");
        let name = program
            .file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let runtime = RUNTIMES.contains(&&*name);
        // The folder a program works in is written with a slash at the end.
        let folder = program.folder.map(|f| lower(&f)).unwrap_or_default();
        if mentions(&command, &top)
            || (runtime && (mentions(&command, &around) || mentions(&folder, &around)))
        {
            return Ok(Some(Busy::Working {
                program: program.file,
                folder: project.to_owned(),
            }));
        }
    }
    // Cargo guards its downloads with locks beside `registry`, which holds `path`.
    for up in path.ancestors().skip(1).take(2) {
        for name in [".package-cache", ".package-cache-mutate"] {
            if held(&up.join(name))? {
                return Ok(Some(Busy::Building));
            }
        }
    }
    let now = SystemTime::now();
    let mut folders = vec![path.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(verbatim(&folder))? {
            let entry = entry?;
            let (meta, path) = (entry.metadata()?, folder.join(entry.file_name()));
            // A clock set back a little makes a time look like the future. A date far
            // ahead is just wrong, and would block the folder for good.
            let recent = |t: io::Result<SystemTime>| {
                t.is_ok_and(|t| match now.duration_since(t) {
                    Ok(ago) => ago < quiet,
                    Err(ahead) => ahead.duration() < quiet.min(DAY),
                })
            };
            if recent(meta.modified()) || recent(meta.created()) {
                return Ok(Some(Busy::JustChanged(path)));
            }
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                folders.push(path);
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with(".cargo-") && name.ends_with("lock") && held(&path)? {
                return Ok(Some(Busy::Building));
            }
            let end = name.rsplit_once('.').map_or("", |n| n.1);
            if matches!(end, "exe" | "dll" | "node" | "pyd")
                && meta.file_attributes() & READ_ONLY == 0
                && loaded(&path)
            {
                return Ok(Some(Busy::Running(path)));
            }
        }
    }
    Ok(None)
}

/// Windows won't open a running program or a loaded part of one for writing.
/// Nothing is written.
pub(crate) fn loaded(path: &Path) -> bool {
    OpenOptions::new()
        .write(true)
        .share_mode(7)
        .open(verbatim(path))
        .is_err()
}

fn held(path: &Path) -> io::Result<bool> {
    let file = match OpenOptions::new()
        .read(true)
        .share_mode(7)
        .open(verbatim(path))
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => return Ok(true),
        Err(e) => return Err(e),
    };
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Bytes that won't come back, because the same files are also used elsewhere.
///
/// Windows tells how many names a file has only once it is open, and a project can hold
/// a hundred thousand files. Tools share whole packages, so the biggest file in a
/// folder speaks for the rest. This decides only what is promised, never what is safe.
pub fn shared(top: &Path) -> io::Result<u64> {
    let mut seen: HashMap<u64, (u32, u32, u64)> = HashMap::new();
    let mut folders = vec![top.to_owned()];
    while let Some(folder) = folders.pop() {
        let mut files = Vec::new();
        for entry in fs::read_dir(verbatim(&folder))? {
            let entry = entry?;
            let (meta, path) = (entry.metadata()?, folder.join(entry.file_name()));
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                folders.push(path);
            } else {
                files.push((meta.len(), path));
            }
        }
        files.sort_unstable_by_key(|f| std::cmp::Reverse(f.0));
        for (n, (_, path)) in files.iter().enumerate() {
            let (id, names, size) = win::names_of(path)?;
            if names > 1 {
                seen.entry(id).or_insert((0, names, size)).0 += 1;
            } else if n == 0 {
                break;
            }
        }
    }
    Ok(seen
        .values()
        .filter(|(here, names, _)| here < names)
        .map(|s| s.2)
        .sum())
}

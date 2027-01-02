//! Whether something is using a folder right now.

use std::{
    fs::{OpenOptions, TryLockError},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use diskpier_core::{
    inside::{Kind, Seen},
    verbatim,
};

use crate::win::Program;

const READ_ONLY: u32 = 1;
const SHARING_VIOLATION: i32 = 32;
const DAY: Duration = Duration::from_secs(86_400);

#[derive(Debug, PartialEq)]
pub enum Busy {
    /// A program inside is running, or one of its parts is loaded.
    Running(PathBuf),
    /// A program that reads its files as it goes, such as Node, works in this project.
    Working { program: PathBuf, folder: PathBuf },
    /// The same kind of program, and Windows won't say where it works.
    Unclear(PathBuf),
    /// A build holds its lock.
    Building,
    /// Something inside changed a moment ago.
    JustChanged(PathBuf),
}

/// Programs that load more of their files while they run, without keeping them open.
pub const RUNTIMES: [&str; 13] = [
    "node", "bun", "deno", "python", "pythonw", "python3", "electron", "ruby", "php", "java",
    "javaw", "dotnet", "msbuild",
];

/// Whether `text` mentions `folder` or something in it. Both are in lower case.
fn mentions(text: &str, folder: &str) -> bool {
    text.match_indices(folder).any(|(at, _)| {
        !text[at + folder.len()..].starts_with(|c: char| c.is_alphanumeric() || "-_. ".contains(c))
    })
}

fn stem(program: &Program) -> String {
    let name = program.file.file_stem().unwrap_or_default();
    name.to_string_lossy().to_lowercase()
}

/// A tool that is running and uses its cache without saying so in a way [`busy`] sees.
/// Gradle stays in memory after a build and remembers which files it has.
pub fn tool(kind: Kind, cache: &Path, programs: &[Program]) -> Option<Busy> {
    let home = cache.parent().unwrap_or(cache);
    let home = home.to_string_lossy().to_lowercase();
    let uses = |p: &&Program| match kind {
        Kind::GradleCache => {
            let command = p.command.as_deref().unwrap_or_default().to_lowercase();
            let command = command.replace('/', "\\");
            // Most of the time it says which `.gradle` folder it was started from.
            matches!(&*stem(p), "java" | "javaw")
                && command.contains("org.gradle")
                && (mentions(&command, &home) || !command.contains(r"\.gradle\"))
        }
        // Editors run `gopls`, which reads the code of every module a project uses.
        Kind::GoBuild | Kind::GoModules => matches!(&*stem(p), "go" | "gopls"),
        // A program started from its project can load packages from there at any time.
        Kind::Nuget => matches!(&*stem(p), "dotnet" | "msbuild" | "nuget"),
        _ => false,
    };
    programs.iter().find(uses).map(|p| Busy::Working {
        program: p.file.clone(),
        folder: cache.to_owned(),
    })
}

/// A running program that uses `path`. `project` is the folder whose programs may need it.
pub fn program(path: &Path, project: &Path, programs: &[Program]) -> Option<Busy> {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    let (top, around) = (lower(path), lower(project));
    for program in programs {
        let file = lower(&program.file);
        if file
            .strip_prefix(&*top)
            .is_some_and(|r| r.starts_with('\\'))
        {
            return Some(Busy::Running(program.file.clone()));
        }
        let command = program
            .command
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .replace('/', "\\");
        let runtime = RUNTIMES.contains(&&*stem(program));
        // The folder a program works in is written with a slash at the end.
        let folder = program.folder.as_deref().map(lower).unwrap_or_default();
        if mentions(&command, &top)
            || (runtime && (mentions(&command, &around) || mentions(&folder, &around)))
        {
            return Some(Busy::Working {
                program: program.file.clone(),
                folder: project.to_owned(),
            });
        }
        if program.unclear && path != project {
            return Some(Busy::Unclear(program.file.clone()));
        }
    }
    None
}

/// Cargo guards its downloads with locks beside `registry`, which holds `path`.
pub fn downloading(path: &Path) -> io::Result<bool> {
    for up in path.ancestors().skip(1).take(2) {
        for name in [".package-cache", ".package-cache-mutate"] {
            if held(&up.join(name))? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether one file or folder inside shows that something is using them all.
pub fn inside(e: &Seen, now: SystemTime, quiet: Duration) -> io::Result<Option<Busy>> {
    // A clock set back a little makes a time look like the future. A date far
    // ahead is just wrong, and would block the folder for good.
    let recent = |t: io::Result<SystemTime>| {
        t.is_ok_and(|t| match now.duration_since(t) {
            Ok(ago) => ago < quiet,
            Err(ahead) => ahead.duration() < quiet.min(DAY),
        })
    };
    if recent(e.meta.modified()) || recent(e.meta.created()) {
        return Ok(Some(Busy::JustChanged(e.path.to_owned())));
    }
    if e.link || e.folder {
        return Ok(None);
    }
    if e.name.starts_with(".cargo-") && e.name.ends_with("lock") && held(e.path)? {
        return Ok(Some(Busy::Building));
    }
    let end = e.name.rsplit_once('.').map_or("", |n| n.1);
    let used = matches!(end, "exe" | "dll" | "node" | "pyd")
        && e.meta.file_attributes() & READ_ONLY == 0
        && loaded(e.path);
    Ok(used.then(|| Busy::Running(e.path.to_owned())))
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

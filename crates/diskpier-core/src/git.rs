//! Questions for Git. Every one only reads, never takes a lock that could get in
//! the way of a person or a coding agent, and never runs a project's own commands.

use std::{
    env, fs,
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{OnceLock, mpsc},
    thread,
    time::Duration,
};

use crate::win;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Git on a stuck or enormous project must not hold everything up.
const PATIENCE: Duration = Duration::from_secs(15);

/// The Git that a terminal would start. Never one that lies next to DiskPier.
fn program() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    let find = || {
        env::split_paths(&env::var_os("PATH")?)
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join("git.exe"))
            .find(|file| file.is_file())
    };
    FOUND.get_or_init(find).as_deref()
}

/// Exit code and output, or `None` if Git is missing or took too long.
fn git(root: &Path, args: &[String]) -> Option<(i32, Vec<u8>)> {
    let mut command = Command::new(program()?);
    command
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    // Any of these could make Git answer about something other than `root`.
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_NAMESPACE",
        "GIT_CEILING_DIRECTORIES",
        "GIT_LITERAL_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
    ] {
        command.env_remove(name);
    }
    let mut child = command.spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut out = Vec::new();
        let done = pipe.read_to_end(&mut out).is_ok();
        let _ = send.send(done.then_some(out));
    });
    let out = receive.recv_timeout(PATIENCE).ok().flatten();
    if out.is_none() {
        let _ = child.kill();
    }
    let status = child.wait().ok()?;
    Some((status.code()?, out?))
}

fn read(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    git(root, &args).filter(|o| o.0 == 0).map(|o| o.1)
}

/// `None` means Git couldn't say, which is never the same as "no".
pub fn is_ignored(root: &Path, path: &str) -> Option<bool> {
    let args = ["check-ignore", "-q", "--", path].map(str::to_owned);
    match git(root, &args)?.0 {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

pub fn has_tracked_files(root: &Path, path: &str) -> Option<bool> {
    // Windows doesn't care about capitals, but Git's own list does.
    let path = format!(":(icase,literal){path}");
    read(root, &["ls-files", "-z", "--", &path]).map(|o| !o.is_empty())
}

/// Files changed or added since the last commit.
pub fn unsaved(root: &Path) -> Option<usize> {
    // A project can set commands for Git to run on its files. Turn each one off.
    let names = git(
        root,
        &["config", "-z", "--name-only", "--get-regexp", r"^filter\."].map(str::to_owned),
    )?;
    let mut args = Vec::new();
    for key in String::from_utf8(names.1).ok()?.split('\0') {
        let Some((filter, _)) = key.rsplit_once('.') else {
            continue;
        };
        // Git splits `-c` at the first `=`, so such a name can't be turned off.
        if filter.contains('=') {
            return None;
        }
        for (setting, value) in [("clean", ""), ("process", ""), ("required", "false")] {
            args.extend(["-c".into(), format!("{filter}.{setting}={value}")]);
        }
    }
    args.extend(
        [
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--ignore-submodules=dirty",
        ]
        .map(str::to_owned),
    );
    let (code, out) = git(root, &args)?;
    (code == 0).then(|| out.split(|b| *b == 0).filter(|e| !e.is_empty()).count())
}

/// Commits here that no server has, and whether there is a server at all.
pub fn unpushed(root: &Path) -> Option<(usize, bool)> {
    let remote = !read(root, &["remote"])?.is_empty();
    let count = read(root, &["rev-list", "--count", "HEAD", "--not", "--remotes"])?;
    Some((String::from_utf8(count).ok()?.trim().parse().ok()?, remote))
}

/// The main project folder that the project at `root` belongs to. A worktree
/// answers with the project it was made from. For a name only, never as proof.
pub fn main_project(root: &Path) -> Option<PathBuf> {
    let dot = win::verbatim(&root.join(".git"));
    if dot.is_dir() {
        return Some(root.to_owned());
    }
    let text = fs::read_to_string(dot).ok()?;
    let target = text
        .trim()
        .strip_prefix("gitdir:")?
        .trim()
        .replace('/', "\\");
    let at = target.find(r"\.git\worktrees\")?;
    Some(PathBuf::from(&target[..at]))
}

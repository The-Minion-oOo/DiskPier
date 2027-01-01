//! Questions for Git. Every one only reads, never takes a lock that could get in
//! the way of a person or a coding agent, and never runs a project's own commands.

use std::{
    collections::HashSet,
    env, fs,
    io::{Read, Write},
    os::windows::process::CommandExt,
    panic,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    slice,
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
    git_with(root, args, None)
}

/// The same, with a text for Git to read.
fn git_with(root: &Path, args: &[String], text: Option<String>) -> Option<(i32, Vec<u8>)> {
    let mut command = Command::new(program()?);
    command
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(match text {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        })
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
        "GIT_LITERAL_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_REDIRECT_STDIN",
        "GIT_REDIRECT_STDOUT",
        "GIT_REDIRECT_STDERR",
    ] {
        command.env_remove(name);
    }
    // If this project is damaged, Git would answer for the one around it.
    if let Some(above) = root.parent() {
        // Git would take that for two folders.
        if above.to_str()?.contains(';') {
            return None;
        }
        command.env("GIT_CEILING_DIRECTORIES", above);
    }
    let mut child = command.spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    if let (Some(text), Some(mut input)) = (text, child.stdin.take()) {
        // If Git ends early, this does too.
        thread::spawn(move || input.write_all(text.as_bytes()));
    }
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

/// A folder in a project, and files beside it that matter. Paths start at the project and
/// have `/` in them.
#[derive(Debug, Clone)]
pub struct Question {
    pub folder: String,
    pub beside: Vec<String>,
}

/// `None` means Git couldn't say, which is never the same as "no".
#[derive(Debug, Clone)]
pub struct Answer {
    /// Whether Git was told to ignore the folder.
    pub ignored: Option<bool>,
    /// What Git has of the files beside it and in the folder. In lower case.
    pub tracked: Option<Vec<String>>,
}

/// Starting Git takes the most time, so this asks about many folders of one project at
/// once. The answers are in the same order.
pub fn about(root: &Path, questions: &[Question]) -> Vec<Answer> {
    ask(questions, &|some| {
        both(|| tracked(root, some), || ignored(root, some))
    })
}

/// The same for a project further up. What it ignores says nothing about the folders of a
/// project inside it.
pub fn about_from_above(root: &Path, questions: &[Question]) -> Vec<Answer> {
    ask(questions, &|some| {
        (tracked(root, some), Some(vec![false; some.len()]))
    })
}

type Answers = (Option<Vec<Vec<String>>>, Option<Vec<bool>>);

fn ask(questions: &[Question], git: &dyn Fn(&[Question]) -> Answers) -> Vec<Answer> {
    // A command line has room for 32,767 characters.
    let mut length = 0;
    let fits = |q: &&Question| {
        let paths = q.beside.iter().chain([&q.folder]);
        length += paths.map(|p| p.len() + 24).sum::<usize>();
        length < 24_000
    };
    let n = questions.iter().take_while(fits).count();
    let (some, more) = questions.split_at(n.max(1).min(questions.len()));
    let mut out: Vec<Answer> = match git(some) {
        // One odd folder must not change what Git says about the others.
        (None, _) | (_, None) if some.len() > 1 => {
            let alone = |q| ask(slice::from_ref(q), git);
            some.iter().flat_map(alone).collect()
        }
        (tracked, ignored) => {
            let mut tracked = tracked.map(Vec::into_iter);
            let mut ignored = ignored.map(Vec::into_iter);
            let answer = |_| Answer {
                tracked: tracked.as_mut().and_then(Iterator::next),
                ignored: ignored.as_mut().and_then(Iterator::next),
            };
            some.iter().map(answer).collect()
        }
    };
    if !more.is_empty() {
        out.extend(ask(more, git));
    }
    out
}

/// Asks two things at once.
pub fn both<A, B: Send>(a: impl FnOnce() -> A, b: impl FnOnce() -> B + Send) -> (A, B) {
    thread::scope(|s| {
        let b = s.spawn(b);
        let a = a();
        (a, b.join().unwrap_or_else(|e| panic::resume_unwind(e)))
    })
}

fn ignored(root: &Path, questions: &[Question]) -> Option<Vec<bool>> {
    let args = ["check-ignore", "-z", "--stdin"].map(str::to_owned);
    let text = questions
        .iter()
        .map(|q| format!("{}\0", q.folder))
        .collect();
    // It ends with 1 if none of them are.
    let (_, out) = git_with(root, &args, Some(text)).filter(|o| matches!(o.0, 0 | 1))?;
    let out = String::from_utf8(out).ok()?;
    let out: HashSet<&str> = out.split_terminator('\0').collect();
    let known = |o: &&str| questions.iter().any(|q| q.folder == **o);
    (out.iter().all(known)).then(|| {
        let is = |q: &Question| out.contains(&*q.folder);
        questions.iter().map(is).collect()
    })
}

/// A project can be set up to have its files somewhere else. Then its list has other paths in
/// it, and finds nothing for those that DiskPier asks about.
fn is_here(root: &Path) -> bool {
    read(root, &["rev-parse", "--is-inside-work-tree"]).is_some_and(|o| o.trim_ascii() == b"true")
}

fn tracked(root: &Path, questions: &[Question]) -> Option<Vec<Vec<String>>> {
    let paths = questions
        .iter()
        .flat_map(|q| q.beside.iter().chain([&q.folder]));
    // Windows doesn't care about capitals, but Git's own list does.
    let paths = paths.map(|p| format!(":(icase,literal){p}"));
    let args = ["ls-files", "-z", "--"].map(str::to_owned);
    let args: Vec<String> = args.into_iter().chain(paths).collect();
    let (list, is_here) = both(|| git(root, &args), || is_here(root));
    let (code, out) = list?;
    let names = String::from_utf8_lossy(&out).to_lowercase();
    if code != 0 || !is_here {
        return None;
    }
    let mut out = vec![Vec::new(); questions.len()];
    let asked: Vec<Vec<String>> = (questions.iter())
        .map(|q| {
            q.beside
                .iter()
                .chain([&q.folder])
                .map(|p| p.to_lowercase())
                .collect()
        })
        .collect();
    for name in names.split_terminator('\0') {
        let within = |p: &String| {
            let rest = name.strip_prefix(&**p);
            p.is_empty() || rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        };
        let mut nobodys = true;
        for (all, _) in (out.iter_mut().zip(&asked)).filter(|(_, a)| a.iter().any(within)) {
            all.push(name.to_owned());
            nobodys = false;
        }
        // It has to be about one of them, just not by a name that fits here.
        if nobodys {
            return None;
        }
    }
    Some(out)
}

/// The names of the project's settings for filters and servers.
pub fn settings(root: &Path) -> Option<Vec<String>> {
    let wanted = r"^(filter|remote)\.";
    let args = ["config", "-z", "--name-only", "--get-regexp", wanted].map(str::to_owned);
    // It ends with 1 if there are none.
    let (_, names) = git(root, &args).filter(|o| matches!(o.0, 0 | 1))?;
    let names = String::from_utf8(names).ok()?;
    Some(names.split('\0').map(str::to_owned).collect())
}

/// Files changed or added since the last commit.
pub fn unsaved(root: &Path, settings: &[String]) -> Option<usize> {
    // A project can set commands for Git to run on its files. Turn each one off.
    let mut args = Vec::new();
    for key in settings.iter().filter(|k| k.starts_with("filter.")) {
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
pub fn unpushed(root: &Path, settings: &[String]) -> Option<(usize, bool)> {
    let remote = settings
        .iter()
        .any(|k| k.starts_with("remote.") && k.ends_with(".url"));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> PathBuf {
        let top = env::temp_dir().join(format!("diskpier-git-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        for (file, text) in [
            (".gitignore", "target/\nÜber/\n"),
            (r"a\package.json", "{}"),
            (r"a\target\mine.txt", "x"),
            (r"b\target\x.o", "x"),
            (r"b\package.json", "{}"),
            (r"c d\target\x.o", "x"),
            (r"e\Über\x.o", "x"),
            (r"e\build\x.o", "x"),
        ] {
            let file = top.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let run = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            assert_eq!(git(&top, &args).unwrap().0, 0, "{args:?}");
        };
        run(&["init", "-q"]);
        run(&[
            "add",
            "-f",
            "a/target/mine.txt",
            "a/package.json",
            ".gitignore",
        ]);
        top
    }

    fn ask(folder: &str, beside: &[&str]) -> Question {
        Question {
            folder: folder.into(),
            beside: beside.iter().map(|b| (*b).into()).collect(),
        }
    }

    #[test]
    fn many_folders_get_the_same_answers_as_one() {
        let top = project("many");
        // Capitals as Windows may have them, and a folder whose name starts like another.
        let all = [
            ask("A/Target", &["a/package.json"]),
            ask("b/target", &["b/package.json"]),
            ask("c d/target", &[]),
            ask("e/Über", &[]),
            ask("e/build", &[]),
            ask("a/tar", &[]),
        ];
        let together = about(&top, &all);
        let have = |i: usize| together[i].tracked.as_ref().unwrap().join(" ");
        assert_eq!(have(0), "a/package.json a/target/mine.txt");
        assert!((1..6).all(|i| have(i).is_empty()));
        let ignored: Vec<_> = together.iter().map(|a| a.ignored.unwrap()).collect();
        assert_eq!(ignored[1..], [true, true, true, false, false]);
        for (q, a) in all.iter().zip(&together) {
            let alone = &about(&top, slice::from_ref(q))[0];
            assert_eq!((&a.tracked, a.ignored), (&alone.tracked, alone.ignored));
        }
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_question_git_refuses_does_not_spoil_the_others() {
        let top = project("odd");
        let all = [
            ask("b/target", &[]),
            ask("../outside", &[]),
            ask("a/target", &[]),
        ];
        let [b, outside, a] = &about(&top, &all)[..] else {
            panic!("three answers")
        };
        assert_eq!((&b.tracked, b.ignored), (&Some(Vec::new()), Some(true)));
        assert_eq!((&outside.tracked, outside.ignored), (&None, None));
        assert_eq!(a.tracked.as_ref().unwrap().len(), 1);
        // Nobody can say anything about a folder that isn't a project.
        fs::remove_dir_all(top.join(".git")).unwrap();
        fs::write(top.join(".git"), "gitdir: nowhere").unwrap();
        for a in about(&top, &all) {
            assert_eq!((a.tracked, a.ignored), (None, None));
        }
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn more_folders_than_fit_on_a_command_line() {
        let top = project("long");
        let name = "n".repeat(150);
        let mut all: Vec<_> = (0..400)
            .map(|i| ask(&format!("{name}{i}/target"), &[]))
            .collect();
        for q in &all {
            fs::create_dir_all(win::verbatim(&top.join(q.folder.replace('/', "\\")))).unwrap();
        }
        all.push(ask("a/target", &[]));
        let answers = about(&top, &all);
        assert_eq!(answers.len(), 401);
        assert!(answers[..400].iter().all(|a| a.ignored == Some(true)));
        assert_eq!(answers[400].tracked.as_ref().unwrap().len(), 1);
        fs::remove_dir_all(top).unwrap();
    }

    /// Git would go on looking further up, and that project knows nothing about the files.
    #[test]
    fn a_damaged_project_is_not_answered_for_by_the_one_around_it() {
        let top = project("around");
        let inner = top.join("c d");
        fs::create_dir(inner.join(".git")).unwrap();
        fs::write(inner.join(r".git\HEAD"), "broken").unwrap();
        let odd = PathBuf::from(inner.to_str().unwrap().to_uppercase());
        for root in [inner, odd] {
            let [a] = &about(&root, &[ask("target", &[])])[..] else {
                panic!("one answer")
            };
            assert_eq!((&a.tracked, a.ignored), (&None, None), "{root:?}");
        }
        fs::remove_dir_all(top).unwrap();
    }
}

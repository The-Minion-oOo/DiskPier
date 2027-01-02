//! Decides who caused what, and what can be rebuilt.
//!
//! A folder's name alone is never proof. Anything without proof is left alone,
//! and anything DiskPier can't read or Git can't confirm is the person's call.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    thread,
};

use crate::{
    Control, Scan,
    git::{self, Answer, Question, both},
    inside::{self, Kind},
    marks,
    scan::{scan, scan_one},
    win,
};

const NONE: u32 = u32::MAX;
/// Items smaller than this aren't worth anyone's time.
const WORTH_IT: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    /// Proven to come back on its own. The only label that can ever be cleared.
    Rebuildable,
    /// Might be useful to the person. DiskPier only points it out.
    YourCall,
    Keep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Cursor,
    /// What Cursor's docs call it now. Its terminal app has a worktree folder of its own.
    GrokBuild,
}

/// Something inside a rebuildable folder that must stay.
#[derive(Debug, PartialEq)]
pub struct Kept {
    pub path: PathBuf,
    pub bytes: u64,
}

#[derive(Debug)]
pub struct Item {
    pub folder: u32,
    pub path: PathBuf,
    pub what: &'static str,
    pub kind: Option<Kind>,
    pub verdict: Verdict,
    pub why: Vec<String>,
    pub project: String,
    pub agent: Option<Agent>,
    /// Bytes that would be cleared, without what is kept.
    pub bytes: u64,
    pub kept: Vec<Kept>,
    /// Unsaved work close by. It isn't inside the folder, but people want to know.
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct Report {
    /// Biggest first.
    pub items: Vec<Item>,
    pub causes: Vec<String>,
    /// For every scanned folder, an index into `causes`.
    pub cause: Vec<u32>,
}

/// Where Windows keeps things on this PC.
#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    pub local: PathBuf,
    pub roaming: PathBuf,
    pub system: Vec<PathBuf>,
    /// Folders that a cloud service keeps in step with other devices.
    pub synced: Vec<PathBuf>,
}

impl Places {
    pub fn from_env() -> Option<Self> {
        // The real path, because a setting can hold a short name or go through a link.
        let get = |name| {
            let path = PathBuf::from(env::var_os(name).filter(|v| !v.is_empty())?);
            let real = fs::canonicalize(&path).unwrap_or(path);
            let text = real.to_string_lossy();
            Some(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)))
        };
        Some(Self {
            home: get("USERPROFILE")?,
            local: get("LOCALAPPDATA")?,
            roaming: get("APPDATA")?,
            system: [
                "SystemRoot",
                "ProgramFiles",
                "ProgramFiles(x86)",
                "ProgramData",
            ]
            .into_iter()
            .filter_map(get)
            .collect(),
            synced: ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
                .into_iter()
                .filter_map(get)
                .collect(),
        })
    }

    /// The top of the synced folder that holds `path`, which is in lower case.
    fn synced_top<'a>(&self, path: &'a str) -> Option<&'a str> {
        for top in &self.synced {
            if let Some(found) = within(path, &key(top)) {
                return Some(found);
            }
        }
        // Services put their folder in the user folder or at the top of a drive.
        let home = key(&self.home);
        let start = match within(path, &home) {
            Some(_) if path.len() > home.len() => home.len() + 1,
            _ => 3,
        };
        let rest = path.get(start..)?;
        let name = rest.split('\\').next()?;
        let service = matches!(
            name,
            "onedrive" | "dropbox" | "google drive" | "googledrive" | "my drive" | "iclouddrive"
        ) || ["onedrive - ", "dropbox (", "icloud"]
            .iter()
            .any(|s| name.starts_with(s));
        service.then(|| &path[..start + name.len()])
    }

    /// Whether `path`, in lower case, is where programs keep themselves and their
    /// data. Build folders there belong to a program, not to a project.
    fn app_area(&self, path: &str) -> bool {
        let home = key(&self.home);
        // Any person's folder on this PC, not only this one's.
        let users = home.rsplit_once('\\').map_or("", |h| h.0);
        let mut below = None;
        if !users.is_empty() && within(path, users).is_some() {
            below = path.get(users.len() + 1..);
        } else if path.get(1..).is_some_and(|p| p.starts_with(r":\users\")) {
            below = path.get(9..);
        }
        if let Some((_, inside)) = below.and_then(|b| b.split_once('\\')) {
            let first = inside.split('\\').next().unwrap_or(inside);
            return first == "appdata" || first.starts_with('.');
        }
        let top = path
            .get(3..)
            .and_then(|p| p.split('\\').next())
            .unwrap_or("");
        matches!(
            top,
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "windowsapps"
                | "xboxgames"
                | "$recycle.bin"
                | "system volume information"
        ) || [&self.local, &self.roaming]
            .iter()
            .any(|p| within(path, &key(p)).is_some())
    }
}

/// The part of `path` that is `top`, if `path` is that folder or inside it.
fn within<'a>(path: &'a str, top: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(top)?;
    (rest.is_empty() || rest.starts_with('\\') || top.ends_with('\\')).then(|| &path[..top.len()])
}

struct Known {
    kind: Option<Kind>,
    what: &'static str,
    verdict: Verdict,
    why: &'static str,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn known(places: &Places) -> HashMap<String, Known> {
    use Verdict::{Keep, Rebuildable, YourCall};
    let (home, local) = (&places.home, &places.local);
    let models = "You can download these again, but it takes a while. DiskPier can't tell which ones you still use.";
    let chats = "Your saved chats. Deleting them loses the history.";
    let own = "Your own files.";
    let mut map = HashMap::new();
    let mut add = |path: PathBuf, what, verdict, why| {
        let kind = match what {
            "npm download cache" => Some(Kind::Npm),
            "pip download cache" => Some(Kind::Pip),
            "uv download cache" => Some(Kind::Uv),
            "Rust download cache" => Some(Kind::CargoDownloads),
            "Gradle download cache" => Some(Kind::GradleCache),
            "NuGet download cache" => Some(Kind::Nuget),
            "Go build cache" => Some(Kind::GoBuild),
            "Go download cache" => Some(Kind::GoModules),
            _ => None,
        };
        map.insert(
            key(&path),
            Known {
                kind,
                what,
                verdict,
                why,
            },
        );
    };
    add(
        local.join("npm-cache"),
        "npm download cache",
        Rebuildable,
        "npm downloads these again when a project needs them.",
    );
    add(
        local.join(r"pip\cache"),
        "pip download cache",
        Rebuildable,
        "pip downloads these again when a project needs them.",
    );
    add(
        local.join(r"uv\cache"),
        "uv download cache",
        Rebuildable,
        "uv downloads these again. Some files are shared with your projects, so less space may come back.",
    );
    add(
        home.join(r".cargo\registry"),
        "Rust download cache",
        Rebuildable,
        "Cargo downloads these again the next time you build.",
    );
    add(
        home.join(r".gradle\caches"),
        "Gradle download cache",
        Rebuildable,
        "Gradle downloads or makes these again the next time you build.",
    );
    add(
        home.join(r".nuget\packages"),
        "NuGet download cache",
        Rebuildable,
        "NuGet downloads these again the next time you build a .NET project.",
    );
    add(
        local.join("go-build"),
        "Go build cache",
        Rebuildable,
        "Go makes these again the next time you build.",
    );
    add(
        home.join(r"go\pkg\mod"),
        "Go download cache",
        Rebuildable,
        "Go downloads these again when a project needs them.",
    );
    add(
        home.join(r".ollama\models"),
        "Ollama models",
        YourCall,
        models,
    );
    add(
        home.join(r".cache\huggingface"),
        "Hugging Face models",
        YourCall,
        models,
    );
    add(
        home.join(r".lmstudio\models"),
        "LM Studio models",
        YourCall,
        models,
    );
    add(
        home.join("Downloads"),
        "Downloads",
        YourCall,
        "Your own files, so DiskPier never marks them as safe.",
    );
    add(
        local.join("Temp"),
        "Temporary files",
        YourCall,
        "Mostly leftovers, but programs that are open may still need some of them.",
    );
    add(
        local.join("ms-playwright"),
        "Test browsers",
        YourCall,
        "Playwright can download these again.",
    );
    add(
        local.join("Docker"),
        "Docker",
        Keep,
        "Docker keeps everything in a disk file. Clean it up from inside Docker, never by deleting the file.",
    );
    add(
        local.join("wsl"),
        "Linux on Windows",
        Keep,
        "Your Linux files live inside.",
    );
    add(
        local.join(r"Microsoft\Outlook"),
        "Outlook mail",
        Keep,
        "Your mailbox.",
    );
    add(
        home.join(r".claude\projects"),
        "Agent chat history",
        Keep,
        chats,
    );
    add(
        home.join(r".codex\sessions"),
        "Agent chat history",
        Keep,
        chats,
    );
    add(
        home.join(r".codex\archived_sessions"),
        "Agent chat history",
        Keep,
        chats,
    );
    add(
        local.join("Packages"),
        "Microsoft Store apps",
        Keep,
        "Your Store apps keep their data here.",
    );
    add(
        local.join("Programs"),
        "Installed programs",
        Keep,
        "Your programs need these.",
    );
    for name in ["Documents", "Pictures", "Videos", "Music", "Desktop"] {
        // Projects can live in here too, so the walk still looks inside.
        add(home.join(name), "Documents and photos", Keep, own);
    }
    for path in &places.system {
        add(
            path.clone(),
            "Windows and programs",
            Keep,
            "Windows and your programs need these.",
        );
    }
    map
}

/// A folder that looks like build output and still needs its proof checked.
struct Candidate {
    folder: u32,
    path: PathBuf,
    kind: Kind,
    what: &'static str,
    /// Why it comes back, for a download cache.
    why: &'static str,
    /// Every Git project it lies in, the nearest one first. Any of them can hold its files.
    repos: Vec<PathBuf>,
    /// A project file that goes with it is right beside it.
    project_file: bool,
    lock_file: bool,
    /// Inside program data, so an installed app may be using it.
    in_app: bool,
    /// All marks in the folder and below.
    below: u16,
}

pub(crate) struct Tree {
    first: Vec<u32>,
    next: Vec<u32>,
}

impl Tree {
    /// `parents` gives the parent of each folder, with parents before children.
    pub(crate) fn new(parents: impl ExactSizeIterator<Item = u32>) -> Self {
        let n = parents.len();
        let mut tree = Self {
            first: vec![NONE; n],
            next: parents.collect(),
        };
        for i in (1..n).rev() {
            let parent = tree.next[i] as usize;
            tree.next[i] = tree.first[parent];
            tree.first[parent] = i as u32;
        }
        if let Some(root) = tree.next.first_mut() {
            *root = NONE;
        }
        tree
    }
    pub(crate) fn children(&self, folder: u32) -> impl Iterator<Item = u32> {
        let mut at = self.first[folder as usize];
        std::iter::from_fn(move || {
            let now = at;
            (now != NONE).then(|| {
                at = self.next[now as usize];
                now
            })
        })
    }
    /// All marks found in a folder and everything below it.
    fn marks_below(&self, scan: &Scan, folder: u32) -> u16 {
        let (mut all, mut stack) = (0, vec![folder]);
        while let Some(f) = stack.pop() {
            all |= scan.folders[f as usize].marks;
            stack.extend(self.children(f));
        }
        all
    }
}

/// Who is behind some folders. Two projects can share a name, so each has a key.
#[derive(Default)]
struct Causes {
    names: Vec<(String, String)>,
    ids: HashMap<String, u32>,
}

impl Causes {
    /// `at` is the project's folder.
    fn id(&mut self, at: &str, name: &str) -> u32 {
        let key = at.to_lowercase();
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.names.push((at.to_owned(), name.to_owned()));
        self.ids.insert(key, id);
        id
    }
    /// A place Windows or a tool is known to use, rather than a project.
    fn known(&mut self, name: &str) -> u32 {
        self.id(&format!("?{name}"), name)
    }
    /// Names to show. Projects that share one also say which folder they are in.
    fn shown(&self, used: &BTreeSet<u32>, places: &Places) -> Vec<String> {
        let app = |at: &str| places.app_area(&at.to_lowercase());
        let mut count: HashMap<String, (usize, usize)> = HashMap::new();
        for (at, name) in used.iter().map(|i| &self.names[*i as usize]) {
            let seen = count.entry(name.to_lowercase()).or_default();
            if app(at) { seen.1 += 1 } else { seen.0 += 1 }
        }
        self.names
            .iter()
            .map(|(at, name)| {
                let (projects, apps) = count.get(&name.to_lowercase()).copied().unwrap_or_default();
                let up = Path::new(at).parent().and_then(Path::file_name);
                match up.filter(|_| !at.starts_with('?')) {
                    Some(_) if app(at) && projects > 0 => format!("{name} (app data)"),
                    Some(up) if (if app(at) { apps } else { projects }) > 1 => {
                        format!("{name} (in {})", up.to_string_lossy())
                    }
                    _ => name.clone(),
                }
            })
            .collect()
    }
}

const SYSTEM: &str = "Windows and programs";

/// Names that hold projects rather than being one.
const SHELVES: [&str; 9] = [
    "projects",
    "apps",
    "repos",
    "source",
    "src",
    "code",
    "dev",
    "github",
    "worktrees",
];

/// Names too common to tell projects apart. The folder above says more.
const VAGUE: [&str; 10] = [
    "codex", "claude", "app", "apps", "code", "main", "repo", "server", "src", "web",
];

/// What to call the project in this folder, and the folder that name is from.
fn project_name(path: &Path) -> Option<(PathBuf, String)> {
    let part = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let vague = |n: &str| VAGUE.contains(&&*n.to_lowercase());
    let own = part(path)?;
    let above = path.parent().filter(|_| vague(&own)).and_then(|up| {
        let name = part(up)?;
        let lower = name.to_lowercase();
        let holds_many = vague(&name)
            || SHELVES.contains(&&*lower)
            || matches!(&*lower, "documents" | "desktop" | "downloads")
            || up
                .parent()
                .and_then(part)
                .is_some_and(|n| n.eq_ignore_ascii_case("users"));
        (!holds_many).then(|| (up.to_owned(), name))
    });
    Some(above.unwrap_or_else(|| (path.to_owned(), own)))
}

/// Whether `folder` is named after `project`, as in `notepier-v053-release`.
fn named_after(folder: &str, project: &str) -> bool {
    let words = |s: &str| s.to_lowercase().replace([' ', '_'], "-");
    let (folder, project) = (words(folder), words(project));
    project.len() > 3
        && folder
            .strip_prefix(&*project)
            .is_some_and(|r| r.is_empty() || r.starts_with('-'))
}

#[derive(Clone, Copy)]
struct Around {
    cause: u32,
    /// Index into `Walk::repos`.
    repo: u32,
    /// Folders directly inside get a cause of their own.
    shelf: bool,
    /// Some files in this folder or above it are in the cloud.
    cloud: bool,
}

struct Walk<'a> {
    scan: &'a Scan,
    places: &'a Places,
    tree: Tree,
    known: HashMap<String, Known>,
    causes: Causes,
    cause: Vec<u32>,
    /// Each Git project, and the number of the one it lies in.
    repos: Vec<(PathBuf, u32)>,
    /// Causes that are Git projects.
    projects: BTreeSet<u32>,
    /// Agents' worktree folders, and the cause each one was given.
    leftovers: Vec<(u32, String)>,
    items: Vec<Item>,
    candidates: Vec<Candidate>,
}

/// What Git said about projects, so that it's asked only once for folders that are
/// looked at together.
#[derive(Debug, Default)]
pub struct Facts(Mutex<HashMap<PathBuf, Arc<OnceLock<Vec<String>>>>>);

impl Facts {
    fn warnings(&self, repo: &Path) -> Vec<String> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let one = Arc::clone(all.entry(repo.to_owned()).or_default());
        // Others can ask about other projects meanwhile.
        drop(all);
        one.get_or_init(|| warnings(repo)).clone()
    }
}

/// Looks at one folder again, and not at the rest of its project. `facts` is for the
/// warnings about unsaved work. Without it, there are none.
pub fn report_one(
    path: &Path,
    places: &Places,
    control: &Control,
    facts: Option<&Facts>,
) -> io::Result<Option<Item>> {
    // A build folder's proof is beside it. A download cache is known by its place.
    let cache = known(places)
        .get(&key(path))
        .is_some_and(|k| k.kind.is_some());
    let found = match cache {
        true => scan(path, control)?,
        false => scan_one(path, control)?,
    };
    let items = label(&found, places, facts).items;
    Ok(items.into_iter().find(|i| key(&i.path) == key(path)))
}

pub fn report(scan: &Scan, places: &Places) -> Report {
    label(scan, places, Some(&Facts::default()))
}

fn label(scan: &Scan, places: &Places, facts: Option<&Facts>) -> Report {
    let mut walk = Walk {
        scan,
        places,
        tree: Tree::new(scan.folders.iter().map(|f| f.parent)),
        known: known(places),
        causes: Causes::default(),
        cause: vec![0; scan.folders.len()],
        repos: Vec::new(),
        projects: BTreeSet::new(),
        leftovers: Vec::new(),
        items: Vec::new(),
        candidates: Vec::new(),
    };
    walk.run();
    walk.name_leftovers();
    let mut items = prove(scan, &walk.tree, &walk.candidates, facts);
    items.append(&mut walk.items);
    let used = walk.cause.iter().copied().collect();
    let causes = walk.causes.shown(&used, places);
    for item in &mut items {
        item.project
            .clone_from(&causes[walk.cause[item.folder as usize] as usize]);
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    Report {
        items,
        causes,
        cause: walk.cause,
    }
}

/// Whether Windows and Git both take this path literally.
fn plain(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|p| !p.contains('\u{FFFD}') && p.split('\\').all(|n| !n.ends_with(['.', ' '])))
}

impl Walk<'_> {
    fn run(&mut self) {
        let places = self.places;
        let system = self.causes.known(SYSTEM);
        let home = key(&places.home);
        let appdata = places
            .local
            .parent()
            .map(Path::to_owned)
            .unwrap_or_default();
        let shelves = [
            &places.home,
            &places.local,
            &places.roaming,
            &appdata.join("LocalLow"),
        ]
        .map(|p| key(p));
        let mut start = Around {
            cause: system,
            repo: NONE,
            shelf: false,
            cloud: false,
        };
        // The scan may start inside a project.
        let top = PathBuf::from(&*self.scan.folders[0].name);
        let mut above: Vec<&Path> = top.ancestors().skip(1).collect();
        // One that can't be looked at counts, and then Git has to say more.
        above.retain(|p| !matches!(win::verbatim(&p.join(".git")).try_exists(), Ok(false)));
        for repo in above.into_iter().rev() {
            start.repo = self.add_repo(repo.to_owned(), start.repo);
        }
        let mut path = String::new();
        let mut stack = vec![(0u32, 0usize, start)];
        while let Some((at, keep, mut around)) = stack.pop() {
            path.truncate(keep);
            if !path.is_empty() && !path.ends_with('\\') {
                path.push('\\');
            }
            let folder = &self.scan.folders[at as usize];
            path.push_str(&folder.name);
            let lower = path.to_lowercase();
            let name = folder.name.to_lowercase();
            let parent = around;
            let home_level =
                lower.rsplit_once('\\').is_some_and(|(up, _)| up == home) && lower != home;
            around.cloud |= folder.marks & marks::CLOUD != 0;

            // 1. Places Windows or a tool is known to use.
            if let Some(k) = self.known.get(&lower) {
                around.cause = self.causes.known(k.what);
                around.shelf = false;
                self.cause[at as usize] = around.cause;
                let look_inside = k.what == "Documents and photos";
                let (kind, what, verdict, why) = (k.kind, k.what, k.verdict, k.why);
                if let Some(kind) = kind {
                    if folder.total >= WORTH_IT {
                        self.candidate(at, &path, kind, what, why, around);
                    }
                } else if !look_inside {
                    self.add(at, &path, what, verdict, why);
                }
                if !look_inside {
                    self.fill(at, around.cause);
                    continue;
                }
            } else if !places.app_area(&lower)
                && let Some(top) = places.synced_top(&lower)
            {
                around.cause = self.causes.known("Synced files");
                if top == lower || at == 0 {
                    let why = "Synced files. Deleting them here also deletes them everywhere else.";
                    self.add(at, &path, "Synced files", Verdict::Keep, why);
                }
                self.fill(at, around.cause);
                continue;
            } else if at == 0 {
            } else if shelves.contains(&lower) {
                around.cause = self.causes.known("Other files");
                around.shelf = true;
            } else if folder.parent == 0 && self.scan.folders[0].name.ends_with('\\') {
                around.cause = if name == "users" {
                    self.causes.known("Other files")
                } else {
                    self.causes.id(&path, &folder.name)
                };
            } else if parent.shelf && parent.repo == NONE {
                around.cause = self.causes.id(&path, &folder.name);
                around.shelf = !name.starts_with('.')
                    && ((home_level && name != "appdata") || SHELVES.contains(&&*name));
            }
            // An agent's worktree. If Git still knows it, step 2 names its project.
            if parent.repo == NONE
                && lower.rsplit_once('\\').is_some_and(|(up, _)| {
                    [r"\.codex", r"\.cursor", r"\.grok"].iter().any(|tool| {
                        up.strip_suffix(r"\worktrees")
                            .is_some_and(|u| u.ends_with(tool))
                    })
                })
            {
                around.cause = self.causes.id(&path, &folder.name);
                self.leftovers.push((around.cause, folder.name.to_string()));
            }

            // 2. Projects. A worktree belongs to the project it was made from. Any kind
            // of `.git` counts, because Git itself will be asked about what's inside.
            if folder.marks & marks::GIT != 0 {
                around.repo = self.add_repo(PathBuf::from(&path), parent.repo);
                around.shelf = false;
                let main = git::main_project(Path::new(&path));
                // A project inside another one, such as a submodule, keeps its name.
                if (main.is_some() || parent.repo == NONE)
                    && let Some((from, n)) = project_name(&main.unwrap_or_else(|| (&path).into()))
                {
                    around.cause = self.causes.id(&from.to_string_lossy(), &n);
                    self.projects.insert(around.cause);
                }
            }
            self.cause[at as usize] = around.cause;
            if name == ".git" {
                self.fill(at, around.cause);
                continue;
            }

            // 3. Build output.
            if at != 0
                && let Some((kind, what)) = self.kind(at, &name)
            {
                // An installed app's own build folder is part of that app, even when the
                // app is a Git project. Agents' worktrees are the exception.
                let in_app = places.app_area(&lower) && agent(Path::new(&path)).is_none();
                if folder.total >= WORTH_IT && (kind == Kind::Cargo || !in_app) {
                    self.candidate(at, &path, kind, what, "", around);
                }
                self.fill(at, around.cause);
                continue;
            }
            let length = path.len();
            stack.extend(self.tree.children(at).map(|c| (c, length, around)));
        }
    }

    /// `around` is the project that this one lies in.
    fn add_repo(&mut self, path: PathBuf, around: u32) -> u32 {
        self.repos.push((path, around));
        self.repos.len() as u32 - 1
    }

    fn repos_around(&self, nearest: u32) -> Vec<PathBuf> {
        let at = |n: u32| self.repos.get(n as usize);
        let all = std::iter::successors(at(nearest), |(_, around)| at(*around));
        all.map(|(path, _)| path.clone()).collect()
    }

    /// A removed worktree can leave files behind with nothing that links them to
    /// their project. Its folder name is a hint, good enough for a name only.
    fn name_leftovers(&mut self) {
        let name = |c: u32| &*self.causes.names[c as usize].1;
        let mut renamed = HashMap::new();
        for (cause, folder) in &self.leftovers {
            let mut fits: Vec<u32> = self
                .projects
                .iter()
                .copied()
                .filter(|p| p != cause && named_after(folder, name(*p)))
                .collect();
            fits.sort_by_key(|p| std::cmp::Reverse(name(*p).len()));
            // Two projects with the same name would make it a guess.
            if let Some(best) = fits.first()
                && !fits
                    .get(1)
                    .is_some_and(|p| name(*p).eq_ignore_ascii_case(name(*best)))
            {
                renamed.insert(*cause, *best);
            }
        }
        for cause in &mut self.cause {
            if let Some(project) = renamed.get(cause) {
                *cause = *project;
            }
        }
    }

    fn kind(&self, at: u32, name: &str) -> Option<(Kind, &'static str)> {
        let folder = &self.scan.folders[at as usize];
        let beside = self.scan.folders[folder.parent as usize].marks;
        let cargo = marks::CACHE_TAG | marks::RUSTC_INFO;
        Some(match name {
            _ if folder.marks & cargo == cargo => (Kind::Cargo, "Rust build files"),
            "node_modules" => (Kind::Packages, "Website packages"),
            ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".parcel-cache" | ".vite"
            | ".angular"
                if beside & marks::PACKAGE_JSON != 0 =>
            {
                (Kind::WebCache, "Website build cache")
            }
            "build" if beside & marks::GRADLE != 0 && self.has_gradle_parts(at) => {
                (Kind::Gradle, "Gradle build files")
            }
            "obj" if beside & marks::DOTNET != 0 => (Kind::DotNet, ".NET build files"),
            "bin" if beside & marks::DOTNET != 0 => (Kind::Output, "Finished builds"),
            "dist" | "out" | "build" | "release"
                if beside & (marks::PACKAGE_JSON | marks::GRADLE | marks::CARGO_TOML) != 0 =>
            {
                (Kind::Output, "Finished builds")
            }
            _ => return None,
        })
    }

    fn has_gradle_parts(&self, at: u32) -> bool {
        self.tree.children(at).any(|f| {
            let name = self.scan.folders[f as usize].name.to_lowercase();
            inside::GRADLE_PARTS.contains(&&*name)
        })
    }

    fn candidate(
        &mut self,
        at: u32,
        path: &str,
        kind: Kind,
        what: &'static str,
        why: &'static str,
        around: Around,
    ) {
        // The proof has to be right beside the folder. A project file further up
        // may belong to something else.
        let folders = &self.scan.folders;
        let beside = folders[folders[at as usize].parent as usize].marks;
        let wanted = match kind {
            Kind::Cargo => marks::CARGO_TOML,
            Kind::Gradle => marks::GRADLE,
            Kind::DotNet => marks::DOTNET,
            _ => marks::PACKAGE_JSON,
        };
        let mut below = self.tree.marks_below(self.scan, at);
        if around.cloud {
            below |= marks::CLOUD;
        }
        self.candidates.push(Candidate {
            folder: at,
            path: path.into(),
            kind,
            what,
            why,
            repos: self.repos_around(around.repo),
            project_file: beside & wanted != 0,
            lock_file: beside & marks::JS_LOCK != 0,
            in_app: why.is_empty()
                && self.places.app_area(&path.to_lowercase())
                && agent(Path::new(path)).is_none(),
            below,
        });
    }

    fn fill(&mut self, at: u32, cause: u32) {
        let mut stack = vec![at];
        while let Some(f) = stack.pop() {
            self.cause[f as usize] = cause;
            stack.extend(self.tree.children(f));
        }
    }

    fn add(&mut self, at: u32, path: &str, what: &'static str, verdict: Verdict, why: &str) {
        let bytes = self.scan.folders[at as usize].total;
        if bytes >= WORTH_IT {
            self.items.push(Item {
                folder: at,
                path: path.into(),
                what,
                kind: None,
                verdict,
                why: vec![why.into()],
                project: String::new(),
                agent: None,
                bytes,
                kept: Vec::new(),
                warnings: Vec::new(),
            });
        }
    }
}

/// Runs `job` on every input, a few at a time, and keeps the order.
fn each<T: Sync, R: Send>(inputs: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(inputs.len()));
    thread::scope(|s| {
        for _ in 0..inputs.len().min(6) {
            s.spawn(|| {
                while let Some((i, input)) = {
                    let i = next.fetch_add(1, Relaxed);
                    inputs.get(i).map(|input| (i, input))
                } {
                    let result = job(input);
                    done.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((i, result));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

fn prove(scan: &Scan, tree: &Tree, candidates: &[Candidate], facts: Option<&Facts>) -> Vec<Item> {
    // What only Git can answer, for all folders of a project together.
    let questions = each(candidates, questions);
    // By project, and whether another one lies between. With each, the folder's number and
    // that of the question about it.
    let mut repos: BTreeMap<(&PathBuf, bool), Vec<(usize, usize)>> = BTreeMap::new();
    for (i, c) in candidates.iter().enumerate() {
        for (n, (repo, _)) in c.repos.iter().zip(&questions[i]).enumerate() {
            repos.entry((repo, n > 0)).or_default().push((i, n));
        }
    }
    let repos: Vec<_> = repos.into_iter().collect();
    let answers = each(&repos, |((repo, above), all)| {
        let asked: Vec<Question> = (all.iter())
            .map(|(i, n)| questions[*i][*n].clone())
            .collect();
        match above {
            true => git::about_from_above(repo, &asked),
            false => git::about(repo, &asked),
        }
    });
    let answers: HashMap<(usize, usize), Answer> = (repos.iter().zip(answers))
        .flat_map(|((_, all), a)| all.iter().copied().zip(a))
        .collect();
    let all: Vec<usize> = (0..candidates.len()).collect();
    let judged = each(&all, |i| {
        let asked = questions[*i].iter().enumerate();
        let git = asked.map(|(n, q)| Some((q, answers.get(&(*i, n))?)));
        judge(
            scan,
            tree,
            &candidates[*i],
            &git.collect::<Option<Vec<_>>>()?,
        )
    });
    let mut items: Vec<(Item, Option<&PathBuf>)> = judged
        .into_iter()
        .zip(candidates)
        .filter_map(|(item, c)| Some((item?, c.repos.first())))
        .collect();

    let Some(facts) = facts else {
        return items.into_iter().map(|(i, _)| i).collect();
    };
    let mut repos: Vec<&PathBuf> = items
        .iter()
        .filter(|(i, _)| i.verdict == Verdict::Rebuildable)
        .filter_map(|(_, r)| *r)
        .collect();
    repos.sort();
    repos.dedup();
    let notes: HashMap<&PathBuf, Vec<String>> = repos
        .iter()
        .copied()
        .zip(each(&repos, |r| facts.warnings(r)))
        .collect();
    for (item, repo) in &mut items {
        if let Some(found) = repo.and_then(|r| notes.get(r)) {
            item.warnings.clone_from(found);
        }
    }
    items.into_iter().map(|(i, _)| i).collect()
}

fn warnings(repo: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let settings = git::settings(repo);
    let settings = settings.as_deref();
    let (unsaved, unpushed) = both(
        || settings.and_then(|s| git::unsaved(repo, s)),
        || settings.and_then(|s| git::unpushed(repo, s)),
    );
    match unsaved {
        Some(0) => {}
        Some(n) => out.push(format!("{n} uncommitted file{} nearby", s(n))),
        None => out.push("Git couldn't check for uncommitted files".into()),
    }
    match unpushed {
        Some((_, false)) => out.push("This project has no online copy".into()),
        Some((0, true)) => {}
        Some((n, true)) => out.push(format!("{n} commit{} not online", s(n))),
        None => out.push("Git couldn't check for commits that aren't online".into()),
    }
    out
}

fn agent(path: &Path) -> Option<Agent> {
    let path = key(path);
    [
        (r"\.claude\worktrees\", Agent::ClaudeCode),
        (r"\.codex\worktrees\", Agent::Codex),
        (r"\.cursor\worktrees\", Agent::Cursor),
        (r"\.grok\worktrees\", Agent::GrokBuild),
    ]
    .into_iter()
    .find(|(place, _)| path.contains(place))
    .map(|(_, agent)| agent)
}

/// The files that say how to make a folder again, right beside it.
fn project_files(kind: Kind, beside: &Path) -> Vec<PathBuf> {
    let wanted = |name: &str| match kind {
        Kind::Gradle => matches!(name, "build.gradle" | "build.gradle.kts"),
        Kind::DotNet => [".csproj", ".fsproj", ".vbproj"]
            .iter()
            .any(|end| name.ends_with(end)),
        _ => name == "package.json",
    };
    let found = inside::list(beside).unwrap_or_default().into_iter();
    found
        .filter(|f| !f.folder && wanted(&f.name))
        .map(|f| f.path)
        .collect()
}

/// What each Git project around a folder has to say before it can be rebuildable. Nothing
/// for folders that are left alone anyway.
fn questions(c: &Candidate) -> Vec<Question> {
    if !plain(&c.path) || c.below & marks::CLOUD != 0 {
        return Vec::new();
    }
    let inside = |repo: &Path, path: &Path| {
        let inside = path.strip_prefix(repo).ok()?.to_str()?;
        Some(inside.replace('\\', "/"))
    };
    let mut beside = match (asks_for_file(c), c.path.parent()) {
        (true, Some(around)) => project_files(c.kind, around),
        _ => Vec::new(),
    };
    let ask = |repo: &PathBuf| Question {
        // A project around it always has a path to it. If not, Git refuses this one.
        folder: inside(repo, &c.path).unwrap_or_else(|| "..".into()),
        // Only the nearest one has to have the project's own files.
        beside: (beside.drain(..).filter_map(|f| inside(repo, &f))).collect(),
    };
    c.repos.iter().map(ask).collect()
}

/// A person can keep their whole user folder in Git, with programs in it that Git was told
/// to ignore. So Git has to have the project's own file too.
fn asks_for_file(c: &Candidate) -> bool {
    c.project_file && !c.kind.is_cache() && !matches!(c.kind, Kind::Cargo | Kind::Output)
}

fn judge(scan: &Scan, tree: &Tree, c: &Candidate, git: &[(&Question, &Answer)]) -> Option<Item> {
    let mut item = Item {
        folder: c.folder,
        path: c.path.clone(),
        what: c.what,
        kind: Some(c.kind),
        verdict: Verdict::Rebuildable,
        why: Vec::new(),
        project: String::new(),
        agent: agent(&c.path),
        bytes: scan.folders[c.folder as usize].total,
        kept: Vec::new(),
        warnings: Vec::new(),
    };
    let lower = |item: &mut Item, to: Verdict, why: &str| {
        item.verdict = item.verdict.max(to);
        item.why.push(why.into());
    };
    use Verdict::{Keep, YourCall};
    let cache = !c.why.is_empty();

    if !plain(&c.path) {
        lower(
            &mut item,
            YourCall,
            "A folder name in its path ends in a dot or a space, or has unusual characters, so DiskPier won't touch it.",
        );
        return Some(item);
    }
    if c.below & marks::CLOUD != 0 {
        // Looking closer could download files.
        lower(&mut item, YourCall, "Some of it is kept in the cloud.");
        return Some(item);
    }
    if c.below & marks::UNREADABLE != 0 {
        lower(
            &mut item,
            YourCall,
            "Windows won't let DiskPier see everything inside.",
        );
    }
    if c.in_app {
        lower(
            &mut item,
            YourCall,
            "It's stored with your installed programs, so one of them may be using it.",
        );
    }
    if c.below & marks::GIT != 0 && !cache {
        lower(&mut item, YourCall, "Another Git project is stored inside.");
    }

    if cache && inside::is_project(&c.path) {
        let why = "This folder is a project with its own history, so it may hold your work.";
        lower(&mut item, YourCall, why);
    } else if cache && inside::is_in_other_history(&c.path) {
        let why = "It's in a project that isn't in Git, and DiskPier can only ask Git which files are yours.";
        lower(&mut item, YourCall, why);
    }

    let mut ignored = None;
    if let Some(((Question { beside, .. }, nearest), above)) = git.split_first() {
        let tracked = &nearest.tracked;
        ignored = nearest.ignored;
        let has = |name: &str| {
            let (name, tracked) = (name.to_lowercase(), tracked.as_deref().unwrap_or_default());
            tracked.contains(&name)
        };
        let others = beside.iter().filter(|f| has(f)).count();
        // A project further up can have them too, even if the nearest one doesn't know them.
        let mut found = vec![tracked.as_ref().map(|t| t.len() > others)];
        found.extend(
            above
                .iter()
                .map(|(_, a)| a.tracked.as_ref().map(|t| !t.is_empty())),
        );
        if found.contains(&Some(true)) {
            lower(
                &mut item,
                Keep,
                "Git tracks files in here, so it's part of the project.",
            );
            return Some(item);
        }
        if found.contains(&None) {
            lower(
                &mut item,
                YourCall,
                "Git couldn't confirm that none of your files are in here.",
            );
        }
        // A cache is known by its place, so Git doesn't have to know about it.
        if ignored != Some(true) && c.kind != Kind::Output && !cache {
            lower(
                &mut item,
                YourCall,
                "Git isn't set to ignore this folder, so it may be yours.",
            );
        }
        if asks_for_file(c) && others == 0 {
            let name = match c.kind {
                Kind::Gradle => "build.gradle",
                Kind::DotNet => "project file",
                _ => "package.json",
            };
            let why = format!(
                "Git doesn't have this project's {name}, so it may be part of a program you use."
            );
            lower(&mut item, YourCall, &why);
        }
    }

    let real = inside::made_by_tool(c.kind, &c.path);
    match c.kind {
        Kind::Cargo if !real => lower(
            &mut item,
            YourCall,
            "Its marker file wasn't written by Cargo.",
        ),
        Kind::Cargo if c.project_file => {
            item.why.push("Rust makes these files again the next time you build. That includes any program you built here.".into());
        }
        Kind::Cargo => {
            lower(
                &mut item,
                YourCall,
                "Cargo made these files, but the project they belong to isn't here.",
            );
        }
        Kind::Packages if !c.project_file => {
            lower(
                &mut item,
                YourCall,
                "There's no package.json beside it, so DiskPier can't tell how to bring these back.",
            );
        }
        Kind::Packages if !c.lock_file => {
            lower(
                &mut item,
                YourCall,
                "There's no lock file, so installing again could bring different versions.",
            );
        }
        Kind::Packages if !inside::has_locks(c.path.parent()?) => {
            lower(
                &mut item,
                YourCall,
                "DiskPier can't read the lock file, so it can't tell which packages come back.",
            );
        }
        Kind::Packages if c.repos.is_empty() => {
            lower(
                &mut item,
                YourCall,
                "This project isn't in Git, so it may be part of a program you use.",
            );
        }
        Kind::Packages => {
            item.why.push(
                "Installing again brings back the same versions. The lock file lists them.".into(),
            );
        }
        Kind::WebCache | Kind::Gradle | Kind::DotNet if c.repos.is_empty() => {
            lower(
                &mut item,
                YourCall,
                "This project isn't in Git, so DiskPier can't rule out files of yours.",
            );
        }
        Kind::Gradle | Kind::DotNet if !real => lower(
            &mut item,
            YourCall,
            "It doesn't look the way this tool leaves it.",
        ),
        Kind::WebCache | Kind::Gradle | Kind::DotNet => {
            let why = match c.kind {
                Kind::Gradle => {
                    "Gradle makes these again the next time you build. Finished apps and reports in here stay."
                }
                Kind::DotNet => ".NET makes these again the next time you build.",
                _ => "The website tool makes these again when you build or start it.",
            };
            item.why.push(why.into());
            if c.below & marks::SECRET != 0 {
                lower(
                    &mut item,
                    YourCall,
                    "Some file names inside look like keys or passwords.",
                );
            }
        }
        Kind::Output => {
            // Without Git's word that it's output, it's an ordinary folder.
            if ignored != Some(true) {
                return None;
            }
            lower(
                &mut item,
                YourCall,
                "Building makes these again, but older versions and installers in here would be gone.",
            );
        }
        Kind::Uv if uv_links() => {
            lower(
                &mut item,
                YourCall,
                "uv is set to link your projects to these files, so clearing them would break those projects.",
            );
        }
        Kind::Npm
        | Kind::Pip
        | Kind::Uv
        | Kind::CargoDownloads
        | Kind::GradleCache
        | Kind::Nuget
        | Kind::GoBuild
        | Kind::GoModules
            if real =>
        {
            item.why.push(c.why.into())
        }
        Kind::Npm
        | Kind::Pip
        | Kind::Uv
        | Kind::CargoDownloads
        | Kind::GradleCache
        | Kind::Nuget
        | Kind::GoBuild
        | Kind::GoModules => {
            lower(
                &mut item,
                YourCall,
                "It doesn't look the way this tool leaves it.",
            );
        }
    }

    if item.verdict == Verdict::Rebuildable {
        match kept(scan, tree, c) {
            Some(kept) => item.kept = kept,
            None => lower(
                &mut item,
                YourCall,
                "DiskPier couldn't check everything inside.",
            ),
        }
    }
    if !item.kept.is_empty() {
        item.why.push("Some things inside aren't build files, or look like keys, passwords or installers. They would be kept.".into());
    }
    let kept: u64 = item.kept.iter().map(|k| k.bytes).sum();
    item.bytes = item.bytes.saturating_sub(kept);
    (item.bytes >= WORTH_IT).then_some(item)
}

/// Whether uv was told to link projects to its cache, for this whole Windows user. A
/// single project can ask for it too, and that isn't seen here.
fn uv_links() -> bool {
    let file = env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"uv\uv.toml"));
    let text = file.and_then(|f| fs::read_to_string(f).ok());
    env::var("UV_LINK_MODE").is_ok_and(|m| m.trim().eq_ignore_ascii_case("symlink"))
        || text.is_some_and(|t| t.contains("link-mode") && t.contains("symlink"))
}

/// What has to stay when a Rebuildable folder is cleared. `None` if unsure.
fn kept(scan: &Scan, tree: &Tree, c: &Candidate) -> Option<Vec<Kept>> {
    let find = |path: &Path| {
        let mut at = c.folder;
        for part in path.strip_prefix(&c.path).ok()?.iter() {
            let part = part.to_str()?;
            at = tree
                .children(at)
                .find(|f| &*scan.folders[*f as usize].name == part)?;
        }
        Some(at)
    };
    let project = c.path.parent()?;
    let paths = inside::stays(c.kind, &c.path, project).ok()?;
    let mut kept: Vec<Kept> = paths
        .into_iter()
        .map(|path| {
            let bytes = match find(&path) {
                Some(f) => scan.folders[f as usize].total,
                None => fs::symlink_metadata(win::verbatim(&path)).map_or(0, |m| m.len()),
            };
            Kept { path, bytes }
        })
        .collect();
    kept.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    Some(kept)
}

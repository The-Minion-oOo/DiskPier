//! What a build folder may hold, checked on the real folder.
//!
//! Every file and folder needs a [`Rule`] that says why a tool can make it again. What no
//! rule explains belongs to the person and stays, however deep it lies. Labels use this
//! quickly, and clearing uses it on everything inside.

use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

use crate::{locks::Locks, win};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cargo,
    Packages,
    /// Caches that web tools make for themselves.
    WebCache,
    /// Finished output. It can hold installers a person wants to keep.
    Output,
    /// The `build` folder of a Gradle project, such as an Android app.
    Gradle,
    /// The `obj` folder of a .NET project.
    DotNet,
    Npm,
    Pip,
    Uv,
    CargoDownloads,
    GradleCache,
    Nuget,
    GoBuild,
    GoModules,
}

impl Kind {
    /// Whether it's a download or build cache of a tool, known by its place. It stays
    /// where it is, and only folders in it go.
    pub fn is_cache(self) -> bool {
        matches!(
            self,
            Self::Npm
                | Self::Pip
                | Self::Uv
                | Self::CargoDownloads
                | Self::GradleCache
                | Self::Nuget
                | Self::GoBuild
                | Self::GoModules
        )
    }
}

pub struct Inside {
    /// Lower case, for comparing.
    pub name: String,
    pub path: PathBuf,
    /// A real folder, not a link to one.
    pub folder: bool,
    pub link: bool,
}

pub fn list(path: &Path) -> io::Result<Vec<Inside>> {
    fs::read_dir(win::verbatim(path))?
        .map(|entry| {
            let entry = entry?;
            let kind = entry.file_type()?;
            Ok(Inside {
                name: entry.file_name().to_string_lossy().to_lowercase(),
                path: path.join(entry.file_name()),
                folder: kind.is_dir() && !kind.is_symlink(),
                link: kind.is_symlink(),
            })
        })
        .collect()
}

/// Whether the folder looks like the tool really made it.
pub fn made_by_tool(kind: Kind, path: &Path) -> bool {
    let has = |name: &str| win::verbatim(&path.join(name)).exists();
    let text = |name: &str| fs::read_to_string(win::verbatim(&path.join(name))).unwrap_or_default();
    match kind {
        // Cargo writes this file itself, so its text shows who made the folder.
        Kind::Cargo => {
            let t = text("CACHEDIR.TAG");
            t.starts_with("Signature: 8a477f597d28d172789f06886806bc55")
                && t.contains("created by cargo")
        }
        Kind::Npm => has("_cacache"),
        Kind::Pip => has("http-v2") || has("http") || has("wheels"),
        Kind::Uv => has("CACHEDIR.TAG"),
        Kind::CargoDownloads => has("index") && has("cache"),
        Kind::Gradle => GRADLE_PARTS.iter().any(|name| has(name)),
        Kind::DotNet => has("project.assets.json"),
        Kind::GradleCache => text("CACHEDIR.TAG").contains("created by Gradle"),
        Kind::GoBuild => {
            text("README").starts_with("This directory holds cached build artifacts from the Go")
        }
        Kind::GoModules => has(r"cache\download"),
        // Each package in it is checked on its own.
        Kind::Nuget => true,
        Kind::Packages | Kind::WebCache | Kind::Output => true,
    }
}

/// What Gradle and its Android and Kotlin plugins work with in `build`. Finished apps
/// and what is needed to read their crash reports are in `outputs`, which stays.
pub(crate) const GRADLE_PARTS: [&str; 8] = [
    "intermediates",
    "generated",
    "classes",
    "kotlin",
    "tmp",
    "resources",
    "kspcaches",
    "headers",
];

/// Whether `name` is `start` and a number, as in `modules-2` or `files-2.1`.
fn numbered(name: &str, start: &str) -> bool {
    name.strip_prefix(start).is_some_and(|n| {
        n.starts_with(|c: char| c.is_ascii_digit())
            && n.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    })
}

fn is_hex(name: &str, least: usize) -> bool {
    name.len() >= least && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Cargo and others end a name with a number made from what went into it, as in
/// `serde-0123456789abcdef`.
fn is_hashed(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    (stem.rsplit_once('-')).is_some_and(|(name, hash)| !name.is_empty() && is_hex(hash, 16))
}

/// Cargo's folder for one server, as in `index.crates.io-0123456789abcdef`.
fn is_server(name: &str) -> bool {
    (name.rsplit_once('-')).is_some_and(|(_, hash)| is_hex(hash, 16))
}

fn ending(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |n| n.1)
}

/// Whether every version of a NuGet package here came from a server. One from a folder
/// on this PC may be the only copy.
fn from_a_server(version: &Path) -> bool {
    let file = version.join(".nupkg.metadata");
    let text = fs::read_to_string(win::verbatim(&file)).unwrap_or_default();
    let source = text.split_once("\"source\"").map_or("", |t| t.1);
    let source = source.trim_start_matches([' ', ':', '"']).to_lowercase();
    source.starts_with("https://") || source.starts_with("http://")
}

/// npm renames a package like this for a moment, and sometimes leaves it behind:
/// `left` becomes `.left-a1B2c3D4`. Returns that first name in lower case.
fn npm_leftover(path: &Path) -> Option<String> {
    let (name, end) = path
        .file_name()?
        .to_str()?
        .strip_prefix('.')?
        .rsplit_once('-')?;
    (end.len() == 8 && is_random(end)).then(|| name.to_lowercase())
}

/// Whether Cargo put a program or library here when it was finished. Then it is another name
/// for a file in `deps`, or has a `.d` file that lists what it was made from. Without either,
/// somebody copied it here, such as a library that the program needs.
fn is_finished(e: &Entry, built: &[&str]) -> io::Result<bool> {
    let n = e.name.as_str();
    if !built.contains(&ending(n)) {
        return Ok(false);
    }
    if ending(n) == "d" || win::names(&e.path)? > 1 {
        return Ok(true);
    }
    let stem = n.split('.').next().unwrap_or(n);
    let list = |stem: String| win::verbatim(&e.path.with_file_name(stem + ".d")).exists();
    // `my-app` has its debug information in `my_app.pdb`.
    Ok([stem, &stem.replace('_', "-")]
        .into_iter()
        .any(|s| list(s.to_owned()) || list(format!("lib{s}"))))
}

/// Letters and digits that are no word, as in `a1B2c3D4`. `modified` and `Original` could be.
fn is_random(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_alphanumeric())
        && text.bytes().skip(1).any(|b| !b.is_ascii_lowercase())
        && text.bytes().any(|b| !b.is_ascii_uppercase())
}

/// A build that was cut off can leave folders such as `rustcrWT1Zj` behind.
fn rustc_leftover(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    ["rustc", "rmeta"].iter().any(|s| {
        name.strip_prefix(s)
            .is_some_and(|r| r.len() == 6 && is_random(r))
    })
}

/// Windows counts time in steps of 100 ns. An hour is plenty for unpacking and for what
/// a package does when it is installed.
const LATER: u64 = 3600 * 10_000_000;

/// When a tool filled a folder.
#[derive(Clone, Copy, Debug)]
struct Time {
    begun: u64,
    ended: u64,
}

impl Time {
    fn of(folder: &Entry) -> Self {
        let at = folder.meta.creation_time();
        Self {
            begun: at,
            ended: at,
        }
    }
}

/// Why a tool can make something again.
#[derive(Clone, Debug)]
enum Rule {
    /// A tool unpacked the folder at this time, and can unpack it again. What someone
    /// added or changed later wasn't in the package.
    Unpacked(Time),
    /// A package in `node_modules`. It can hold more packages of its own, at this place
    /// in the lock file.
    Package(Time, String),
    /// Files with these endings, and folders with more of them.
    Files(&'static [&'static str]),
    Cargo(Cargo),
    /// `node_modules`, or a folder for one organisation in it. The text is where it is in
    /// the lock file.
    Packages(String, Option<String>),
    /// The store that pnpm keeps in `node_modules`, and two levels in it.
    Store(u8),
    Web(Web),
    /// How deep in Gradle's `intermediates`, and the folder before.
    Gradle(u8, String),
    /// Gradle's own folder for one task. It empties these itself.
    Task,
    GradleTmp,
    /// Copies of the files in the project's `src`, from this folder of it.
    Copies(PathBuf),
    /// `obj`, or a folder for one kind of build in it.
    DotNet(bool),
    /// The top of a download cache.
    Cache(Kind),
    /// Folders named after a hash, or a part of one, down to the files.
    Hashes,
    NpmDownloads,
    /// Each name starts with the time.
    NpmLogs,
    PipWheels,
    Uv(u8),
    Crates(u8),
    CrateSources(u8),
    GradleModules(u8),
    GradleStore,
    /// Like `Unpacked`, but Gradle compiles build scripts in some of them again.
    GradleScript(Time),
    NugetPackage,
    GoDownloads,
    GoSums,
    GoSources,
}

#[derive(Clone, Copy, Debug)]
enum Cargo {
    /// `target`, or the folder for another system in it.
    Top(u8),
    Profile,
    /// `deps`.
    Parts,
    Examples,
    Build,
    /// `build/serde/0123456789abcdef` in newer versions.
    Unit,
    Script,
    Fingerprints,
    Fingerprint,
    Incremental,
    Session,
    Docs,
    DocFiles,
    Packed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Web {
    Top,
    Inside,
    /// Copies of the project's pictures and fonts, each with a hash in its name.
    Media,
}

/// Something in a folder, as Windows lists it.
struct Entry {
    /// Lower case, for comparing.
    name: String,
    path: PathBuf,
    meta: fs::Metadata,
    folder: bool,
    link: bool,
}

/// One thing that [`Part::look`] came by.
pub struct Seen<'a> {
    pub path: &'a Path,
    /// Lower case.
    pub name: &'a str,
    pub meta: &'a fs::Metadata,
    /// A real folder, not a link to one.
    pub folder: bool,
    pub link: bool,
    /// Whether a tool can make it again. What is in a folder that goes can still stay.
    pub goes: bool,
}

/// A folder that is cleared in one go, and why what is in it can be made again.
#[derive(Debug)]
pub struct Part {
    pub path: PathBuf,
    rule: Rule,
}

/// What the rules need to know about the project.
struct Around<'a> {
    project: &'a Path,
    locks: Option<Locks>,
    deep: bool,
    /// When something was last put in, taken from or renamed in the folder being looked at.
    changed: u64,
}

/// The parts of a build folder or cache, and what stays beside them. A cache itself is
/// left where it is, because what is kept in it may be in use.
pub fn parts(kind: Kind, top: &Path) -> io::Result<(Vec<Part>, Vec<PathBuf>)> {
    if !kind.is_cache() {
        let (path, rule) = (top.to_owned(), first(kind));
        return Ok((vec![Part { path, rule }], Vec::new()));
    }
    let (mut parts, mut stays) = (Vec::new(), Vec::new());
    let inside = entries(top)?;
    if is_repository(&inside) {
        return Ok((parts, vec![top.to_owned()]));
    }
    let around = Around {
        project: top,
        locks: None,
        deep: false,
        changed: 0,
    };
    for e in inside {
        match next(&Rule::Cache(kind), &e, &around)? {
            Some(rule) if e.folder => parts.push(Part { path: e.path, rule }),
            // What tells that it's a cache. Nobody has to hear about it.
            Some(_) => {}
            None => stays.push(e.path),
        }
    }
    Ok((parts, stays))
}

fn first(kind: Kind) -> Rule {
    match kind {
        Kind::Cargo => Rule::Cargo(Cargo::Top(0)),
        Kind::Packages => Rule::Packages("node_modules/".into(), None),
        Kind::WebCache => Rule::Web(Web::Top),
        Kind::Gradle => Rule::Gradle(0, String::new()),
        Kind::DotNet => Rule::DotNet(true),
        // Never cleared, so this is never asked.
        Kind::Output => Rule::Files(&[]),
        cache => Rule::Cache(cache),
    }
}

impl Part {
    /// Goes through everything inside and returns what has to stay, without following
    /// links. `project` is the folder that holds this one, which may have been moved away
    /// from it. A folder is told before what is in it.
    ///
    /// Without `deep`, folders whose contents only a tool touches are taken as a whole.
    /// That is good enough to show a label.
    pub fn look(
        &self,
        project: &Path,
        deep: bool,
        each: &mut dyn FnMut(&Seen) -> io::Result<()>,
    ) -> io::Result<Vec<PathBuf>> {
        let locks = match self.rule {
            Rule::Packages(..) => {
                let locks = Locks::read(project)?;
                locks.map(|l| l.with_installed(&self.path))
            }
            _ => None,
        };
        let mut around = Around {
            project,
            locks,
            deep,
            changed: 0,
        };
        let top = Entry {
            name: String::new(),
            path: self.path.clone(),
            meta: fs::symlink_metadata(win::verbatim(&self.path))?,
            folder: true,
            link: false,
        };
        let mut stays = Vec::new();
        // With each folder, whether the one that holds it goes.
        let mut left = vec![(top, Some(self.rule.clone()), true)];
        while let Some((folder, mut rule, above)) = left.pop() {
            let inside = entries(&folder.path)?;
            // Nobody puts an empty folder somewhere to keep it.
            let empty = above && rule.is_none() && inside.is_empty();
            if is_repository(&inside) {
                rule = None;
            }
            let goes = rule.is_some() || empty;
            around.changed = folder.meta.last_write_time();
            each(&Seen {
                path: &folder.path,
                name: &folder.name,
                meta: &folder.meta,
                folder: true,
                link: false,
                goes,
            })?;
            if above && !goes {
                stays.push(folder.path);
            }
            for e in inside {
                let next = match &rule {
                    Some(rule) => next(rule, &e, &around)?,
                    None => None,
                };
                if e.folder {
                    if deep || (goes && !next.as_ref().is_some_and(Rule::is_a_tools_own)) {
                        left.push((e, next, goes));
                    }
                    continue;
                }
                each(&Seen {
                    path: &e.path,
                    name: &e.name,
                    meta: &e.meta,
                    folder: false,
                    link: e.link,
                    goes: next.is_some(),
                })?;
                if goes && next.is_none() {
                    stays.push(e.path);
                }
            }
        }
        Ok(stays)
    }
}

/// What has to stay in a build folder or cache, for a label.
pub(crate) fn stays(kind: Kind, top: &Path, project: &Path) -> io::Result<Vec<PathBuf>> {
    let (parts, mut stays) = parts(kind, top)?;
    for part in parts {
        stays.extend(part.look(project, false, &mut |_| Ok(()))?);
    }
    Ok(stays)
}

/// Whether the project has a lock file that says which packages come back.
pub(crate) fn has_locks(project: &Path) -> bool {
    Locks::read(project).is_ok_and(|l| l.is_some())
}

fn entries(path: &Path) -> io::Result<Vec<Entry>> {
    fs::read_dir(win::verbatim(path))?
        .map(|entry| {
            let entry = entry?;
            let (name, meta) = (entry.file_name(), entry.metadata()?);
            Ok(Entry {
                path: path.join(&name),
                name: name.to_string_lossy().to_lowercase(),
                folder: meta.is_dir() && !meta.is_symlink(),
                link: meta.is_symlink(),
                meta,
            })
        })
        .collect()
}

/// Whether someone's work is kept right here. A folder that can't be read may be that.
pub(crate) fn is_project(folder: &Path) -> bool {
    entries(folder).map_or(true, |inside| is_repository(&inside))
}

/// Whether a folder lies in a project that isn't Git's. What can't be looked at counts too.
pub(crate) fn is_in_other_history(folder: &Path) -> bool {
    let there = |p: PathBuf| !matches!(win::verbatim(&p).try_exists(), Ok(false));
    (folder.ancestors().skip(1)).any(|above| {
        [".hg", ".svn", ".jj"]
            .iter()
            .any(|name| there(above.join(name)))
    })
}

/// Whether someone's work is kept here with its history. A worktree and a submodule have
/// a `.git` file, and a project without working files has its parts right inside.
fn is_repository(inside: &[Entry]) -> bool {
    let has =
        |name: &str, folder: bool| inside.iter().any(|e| e.name == name && e.folder == folder);
    let any = [".git", ".hg", ".svn", ".jj"];
    inside.iter().any(|e| any.contains(&&*e.name))
        || (has("head", false) && has("objects", true) && has("refs", true))
}

impl Rule {
    /// Whether only the tool puts anything in such a folder, so a quick look can pass it.
    fn is_a_tools_own(&self) -> bool {
        matches!(
            self,
            Self::Unpacked(_)
                | Self::Package(..)
                | Self::Hashes
                | Self::Task
                | Self::Store(_)
                | Self::NpmDownloads
                | Self::PipWheels
                | Self::Uv(_)
                | Self::Crates(_)
                | Self::CrateSources(_)
                | Self::GradleModules(_)
                | Self::GradleStore
                | Self::GradleScript(_)
                | Self::NugetPackage
                | Self::GoDownloads
                | Self::GoSums
                | Self::GoSources
                | Self::Cargo(Cargo::Script | Cargo::Unit | Cargo::Fingerprint | Cargo::Session)
        )
    }
}

/// Whether someone added or changed it well after the folder was unpacked.
fn is_later(e: &Entry, unpacked: Time, around: &Around) -> io::Result<bool> {
    let limit = unpacked.ended.saturating_add(LATER);
    let made = e.meta.creation_time();
    if made > limit || (!e.folder && e.meta.last_write_time() > limit) {
        return Ok(true);
    }
    // Moving something keeps its dates, so it can be older than the folder it is in now.
    // pnpm and uv give older files from their store a second name here.
    let moved = made < unpacked.begun && around.changed > limit;
    Ok(moved && (e.folder || win::names(&e.path)? < 2))
}

/// Why `e` can be made again, going by the folder it is in. `None` if nothing says so.
fn next(rule: &Rule, e: &Entry, around: &Around) -> io::Result<Option<Rule>> {
    let n = &*e.name;
    let unpacked = || Rule::Unpacked(Time::of(e));
    let files = Rule::Files;
    // A file needs no rule of its own.
    let fine = |yes: bool| yes.then_some(Rule::Files(&[]));
    Ok(match rule {
        // Python compiles what it runs, and keeps that beside it.
        Rule::Unpacked(_) if e.folder && n == "__pycache__" => Some(files(&["pyc"])),
        // Nobody names their own files like `38248d843219dd1ca561a5bd7e35d947`.
        Rule::Unpacked(at) => {
            let stem = n.split('.').next().unwrap_or(n);
            (!is_later(e, *at, around)? || is_hex(stem, 32)).then(|| rule.clone())
        }
        Rule::Package(at, place) => {
            if e.folder && n == "node_modules" {
                Some(Rule::Packages(format!("{place}/node_modules/"), None))
            } else {
                (!is_later(e, *at, around)?).then_some(Rule::Unpacked(*at))
            }
        }
        // Links in `node_modules` point at packages kept elsewhere, and come back.
        // uv links each wheel to where it unpacked it.
        Rule::Packages(..) | Rule::Store(_) | Rule::Uv(1) if e.link => fine(true),
        // Anywhere else, a tool makes none that are worth the risk.
        _ if e.link => None,
        Rule::Files(ends) if e.folder => (!n.contains(' ')).then_some(files(ends)),
        Rule::Files(ends) => fine(ends.contains(&ending(n)) && !n.contains(' ')),
        Rule::Cargo(at) => cargo(*at, e)?,
        Rule::Packages(place, scope) => packages(place, scope.as_deref(), e, around),
        Rule::Store(depth) => store(*depth, e, around),
        Rule::Web(at) => web(*at, e),
        Rule::Gradle(depth, before) => gradle(*depth, before, e, around.project),
        Rule::Task => {
            // Assets can be nearly anything, but not these.
            let own = [
                "doc", "docx", "xls", "xlsx", "ppt", "pptx", "psd", "one", "heic",
            ];
            (e.folder || !own.contains(&ending(n))).then_some(Rule::Task)
        }
        Rule::GradleTmp if e.folder => Some(match n {
            // Gradle unpacks whole libraries here, with their own notes.
            "expandedarchives" | ".cache" => Rule::Task,
            _ => Rule::GradleTmp,
        }),
        Rule::GradleTmp => fine(
            matches!(
                ending(n),
                "bin" | "mf" | "jar" | "class" | "dex" | "kotlin_module"
            ) || (n.starts_with("jar_extract_") && n.ends_with("_tmp"))
                || n.contains(".uniqueid"),
        ),
        Rule::Copies(from) => {
            let from = from.join(e.path.file_name().unwrap_or_default());
            match fs::symlink_metadata(win::verbatim(&from)) {
                Ok(m) if e.folder => m.is_dir().then_some(Rule::Copies(from)),
                Ok(m) => fine(m.is_file() && m.len() == e.meta.len()),
                // Generated, such as `version.properties`.
                Err(_) if !e.folder => fine(matches!(ending(n), "properties" | "class")),
                Err(_) => None,
            }
        }
        Rule::DotNet(top) => dotnet(*top, e),
        Rule::Cache(kind) => cache(*kind, e),
        // Go keeps whole programs in folders that end like its files.
        Rule::Hashes if e.folder && n.strip_suffix("-d").is_some_and(|h| is_hex(h, 32)) => {
            Some(unpacked())
        }
        Rule::Hashes if e.folder => is_hex(n, 1).then_some(Rule::Hashes),
        // Go ends them with a letter, and pip with `.body`.
        Rule::Hashes => {
            let stem = n.split(['.', '-']).next().unwrap_or(n);
            fine(is_hex(stem, 16) && matches!(&n[stem.len()..], "" | "-a" | "-d" | ".body"))
        }
        Rule::NpmDownloads => match n {
            "content-v2" | "index-v5" if e.folder => Some(Rule::NpmDownloads),
            "sha512" | "sha256" | "sha1" if e.folder => Some(Rule::Hashes),
            "tmp" if e.folder => Some(Rule::NpmDownloads),
            _ if e.folder => is_hex(n, 1).then_some(Rule::Hashes),
            "_lastverified" => fine(true),
            // A download that was cut off.
            _ => fine(is_hex(n, 8)),
        },
        Rule::NpmLogs => fine(
            !e.folder
                && n.starts_with(|c: char| c.is_ascii_digit())
                && (ending(n) == "log" || n.ends_with("-eresolve-report.txt")),
        ),
        Rule::PipWheels if e.folder => is_hex(n, 1).then_some(Rule::PipWheels),
        Rule::PipWheels => fine(ending(n) == "whl" || n == "origin.json"),
        Rule::Uv(depth) => uv(*depth, e),
        // One folder for each server, and then what came from it.
        Rule::Crates(0) | Rule::CrateSources(0) if e.folder && is_server(n) => Some(match rule {
            Rule::Crates(_) => Rule::Crates(1),
            _ => Rule::CrateSources(1),
        }),
        Rule::Crates(1) => match n {
            ".cache" if e.folder => Some(Rule::Crates(2)),
            "config.json" | ".last-updated" | ".cargo-index-lock" | ".cargo-ok" => fine(!e.folder),
            _ => fine(!e.folder && ending(n) == "crate"),
        },
        // Folders with two letters of a name, down to one file for each package.
        Rule::Crates(2..) if e.folder => (n.len() < 3).then_some(Rule::Crates(2)),
        Rule::Crates(2..) => fine(is_index_place(&e.path, n)),
        // Cargo leaves this file once everything is unpacked.
        Rule::CrateSources(1) if e.folder => {
            let done = fs::symlink_metadata(win::verbatim(&e.path.join(".cargo-ok")));
            done.is_ok().then(unpacked)
        }
        Rule::Crates(_) | Rule::CrateSources(_) => None,
        // `files-2.1/group/name/version/hash/file`, and lists of them.
        Rule::GradleModules(0) if e.folder && numbered(n, "files-") => Some(Rule::GradleModules(1)),
        Rule::GradleModules(0) if e.folder => {
            (numbered(n, "metadata-") || numbered(n, "resources-")).then_some(Rule::GradleStore)
        }
        Rule::GradleModules(0) => fine(matches!(ending(n), "lock" | "bin")),
        Rule::GradleModules(4) if e.folder => is_hex(n, 30).then_some(Rule::GradleModules(5)),
        Rule::GradleModules(d @ 1..4) if e.folder => Some(Rule::GradleModules(d + 1)),
        Rule::GradleModules(d) => fine(*d == 5 && !e.folder),
        Rule::GradleStore if e.folder => {
            let hash = n.split('-').next().unwrap_or(n);
            Some(match is_hex(hash, 20) {
                true => Rule::GradleScript(Time::of(e)),
                false => Rule::GradleStore,
            })
        }
        Rule::GradleScript(at) => {
            let own = matches!(ending(n), "kt" | "kts" | "class" | "kotlin_module" | "bin")
                || matches!(n, "ic-state" | "soft.deleted" | "meta-inf");
            (own || !is_later(e, *at, around)?).then(|| rule.clone())
        }
        Rule::GradleStore => fine(
            matches!(
                ending(n),
                "bin" | "lock" | "jar" | "properties" | "class" | "dex" | "receipt" | "module"
            ) || is_hex(n.split('.').next().unwrap_or(n), 20),
        ),
        // Folders with a version in them, and each of those came as one file.
        Rule::NugetPackage => (e.folder && from_a_server(&e.path)).then(unpacked),
        // Checksums by module, as in `left@v1.2.3`, and in a tree of numbered files.
        Rule::GoDownloads if e.folder && n == "sumdb" => Some(Rule::GoSums),
        Rule::GoSums if e.folder => (!n.contains(' ')).then_some(Rule::GoSums),
        Rule::GoSums => fine(
            n.contains("@v")
                || matches!(n, "supported" | "latest")
                || n.bytes().all(|b| b.is_ascii_digit()),
        ),
        Rule::GoDownloads if e.folder => (!n.contains(' ')).then_some(Rule::GoDownloads),
        Rule::GoDownloads => fine(
            matches!(
                ending(n),
                "mod" | "zip" | "info" | "ziphash" | "lock" | "partial"
            ) || matches!(n, "list" | "lock" | "latest"),
        ),
        // `github.com/someone/left@v1.2.3`. Folders on the way there hold no files.
        Rule::GoSources if e.folder => Some(match n.contains("@v") {
            true => unpacked(),
            false => Rule::GoSources,
        }),
        Rule::GoSources => None,
    })
}

/// Cargo's index has `se/rd/serde`, `3/s/syn`, `2/md` and `1/a`.
fn is_index_place(path: &Path, name: &str) -> bool {
    let up = |n: usize| {
        let folder = path.ancestors().nth(n).and_then(Path::file_name);
        folder.map_or(String::new(), |f| f.to_string_lossy().to_lowercase())
    };
    match (&*up(2), &*up(1)) {
        (_, "1") => name.len() == 1,
        (_, "2") => name.len() == 2,
        ("3", first) => name.len() == 3 && name.starts_with(first),
        (a, b) => name.len() > 3 && name.starts_with(&format!("{a}{b}")),
    }
}

/// People and agents do save screenshots and notes in `target`.
fn cargo(at: Cargo, e: &Entry) -> io::Result<Option<Rule>> {
    let n = &*e.name;
    let go = |to: Cargo| Some(Rule::Cargo(to));
    let fine = |yes: bool| yes.then_some(Rule::Files(&[]));
    let is_lock = n.starts_with(".cargo-") && n.ends_with("lock");
    // Cargo 1.100 moved `deps` and `.fingerprint`, but still keeps a lock here.
    let is_profile = |path: &Path| -> io::Result<bool> {
        Ok(list(path)?.iter().any(|e| match e.folder {
            true => matches!(&*e.name, ".fingerprint" | "deps"),
            false => e.name.starts_with(".cargo-") && e.name.ends_with("lock"),
        }))
    };
    let built = [
        "exe", "pdb", "dll", "lib", "rlib", "d", "exp", "rmeta", "ilk", "so", "dylib", "a", "wasm",
        "dwp",
    ];
    let part = built.contains(&ending(n))
        // In a folder that a build left behind when it was cut off.
        || n == "linker-arguments"
        || matches!(ending(n), "o" | "obj" | "dwo" | "bc" | "ll" | "s" | "mir" | "def" | "res")
        || ending(n) == "natvis"
        || is_hashed(n)
        // Rustc writes names that are too long for a message into a file.
        || (n.contains(".long-type-") && n.ends_with(".txt"));
    Ok(match at {
        Cargo::Top(_) if !e.folder => fine(
            is_lock
                || matches!(
                    n,
                    "cachedir.tag"
                        | ".rustc_info.json"
                        | ".rustdoc_fingerprint.json"
                        | ".future-incompat-report.json"
                ),
        ),
        Cargo::Top(depth) => match n {
            "doc" => go(Cargo::Docs),
            "package" => go(Cargo::Packed),
            // Tools that Tauri downloaded.
            ".tauri" => Some(Rule::Unpacked(Time::of(e))),
            "wasm-bindgen" | "cxxbridge" => Some(Rule::Files(&[
                "js", "wasm", "ts", "html", "h", "hpp", "cc", "cpp", "json", "css", "d",
            ])),
            _ if is_profile(&e.path)? => go(Cargo::Profile),
            _ if n.starts_with("flycheck") => go(Cargo::Fingerprint),
            // A target such as `x86_64-pc-windows-msvc`, with profiles inside.
            _ if depth < 3 => {
                let mut leads = false;
                for inner in list(&e.path)?.iter().filter(|i| i.folder) {
                    leads = leads || is_profile(&inner.path)?;
                }
                leads.then_some(Rule::Cargo(Cargo::Top(depth + 1)))
            }
            _ => None,
        },
        Cargo::Profile if !e.folder => fine(is_lock || is_finished(e, &built)?),
        Cargo::Profile => match n {
            "deps" => go(Cargo::Parts),
            "examples" => go(Cargo::Examples),
            "build" => go(Cargo::Build),
            ".fingerprint" => go(Cargo::Fingerprints),
            "incremental" => go(Cargo::Incremental),
            "nsis" | "wix" => Some(Rule::Files(&[
                "nsi", "nsh", "wxs", "wxl", "wixobj", "wixpdb", "exe", "msi", "ico", "bmp", "rtf",
            ])),
            _ => None,
        },
        Cargo::Parts if e.folder => rustc_leftover(&e.path).then_some(Rule::Cargo(Cargo::Parts)),
        Cargo::Parts => fine(part),
        Cargo::Examples => fine(!e.folder && (is_hashed(n) || is_finished(e, &built)?)),
        Cargo::Build if !e.folder => None,
        Cargo::Build if is_hashed(n) => go(Cargo::Script),
        Cargo::Build => {
            // Newer versions have a folder for the package, and the hashes in that.
            let units = list(&e.path)?;
            let all = !units.is_empty() && units.iter().all(|u| u.folder && is_hex(&u.name, 16));
            all.then_some(Rule::Cargo(Cargo::Unit))
        }
        Cargo::Unit if is_hex(n, 16) && e.folder => go(Cargo::Script),
        Cargo::Unit => None,
        // Build scripts unpack whole libraries here, with notes and sample keys.
        Cargo::Script if e.folder => match n {
            "out" => Some(Rule::Unpacked(Time {
                ended: newest_run(e),
                ..Time::of(e)
            })),
            "fingerprint" | "run" => go(Cargo::Fingerprint),
            _ => None,
        },
        Cargo::Script => fine(
            part || n.starts_with("build-script-")
                || matches!(n, "output" | "stderr" | "root-output" | "invoked.timestamp"),
        ),
        Cargo::Fingerprints => {
            (e.folder && is_hashed(n)).then_some(Rule::Cargo(Cargo::Fingerprint))
        }
        Cargo::Fingerprint => {
            let starts = [
                "dep-",
                "lib-",
                "bin-",
                "test-",
                "bench-",
                "example-",
                "doc-",
                "output-",
                "build-script-",
                "run-build-script-",
                "integration-test-",
            ];
            fine(
                !e.folder
                    && (starts.iter().any(|s| n.starts_with(s))
                        || matches!(
                            n,
                            "invoked.timestamp" | "root-output" | "stdout" | "stderr" | "output"
                        )),
            )
        }
        // `name-hash/s-time-random/dep-graph.bin`
        Cargo::Incremental => (e.folder && n.contains('-')).then_some(Rule::Cargo(Cargo::Session)),
        Cargo::Session if e.folder => n.starts_with("s-").then_some(Rule::Files(&[
            "o", "bin", "rmeta", "lock", "bc", "ll", "dwo", "s",
        ])),
        Cargo::Session => fine(n.starts_with("s-") && ending(n) == "lock"),
        Cargo::Docs if e.folder => go(match n {
            "static.files" => Cargo::DocFiles,
            _ => Cargo::Docs,
        }),
        Cargo::Docs => fine(
            matches!(ending(n), "html" | "js" | "css" | "woff2" | "woff")
                || matches!(n, ".lock" | ".rustdoc_fingerprint" | "crates.js"),
        ),
        // Rustdoc's own licences, fonts and pictures, as in `favicon-044be391.svg`.
        Cargo::DocFiles => {
            let stem = n.split('.').next().unwrap_or(n);
            let hash = stem.rsplit_once('-').map_or("", |s| s.1);
            fine(!e.folder && hash.len() == 8 && is_hex(hash, 8))
        }
        Cargo::Packed if e.folder => {
            // `cargo package` unpacks what it packed, to see if it builds.
            let packed = e.path.with_file_name(format!("{n}.crate"));
            (win::verbatim(&packed).exists()).then(|| Rule::Unpacked(Time::of(e)))
        }
        Cargo::Packed => fine(ending(n) == "crate"),
    })
}

/// When a build script last ran. Cargo writes these files right after it, so nothing that
/// the script made is much newer.
fn newest_run(out: &Entry) -> u64 {
    let up = out.path.parent().unwrap_or(&out.path);
    let written = ["output", "stderr", r"run\stdout", r"run\stderr"]
        .iter()
        .filter_map(|f| fs::symlink_metadata(win::verbatim(&up.join(f))).ok())
        .map(|m| m.last_write_time());
    written.fold(out.meta.creation_time(), u64::max)
}

/// Small files that start a package's program.
const BIN: Rule = Rule::Files(&["", "cmd", "ps1", "exe", "bunx"]);

fn packages(place: &str, scope: Option<&str>, e: &Entry, around: &Around) -> Option<Rule> {
    let n = &*e.name;
    let fine = |yes: bool| yes.then_some(Rule::Files(&[]));
    if !e.folder {
        return fine(
            scope.is_none()
                && (matches!(
                    n,
                    ".package-lock.json" | ".modules.yaml" | ".yarn-integrity" | ".yarn-state.yml"
                ) || n.starts_with(".pnpm-workspace-state")),
        );
    }
    if scope.is_none() && n.starts_with('@') {
        return Some(Rule::Packages(place.to_owned(), Some(n.to_owned())));
    }
    let locks = around.locks.as_ref()?;
    let folder = |name: &str| scope.map_or(name.to_owned(), |s| format!("{s}/{name}"));
    let full = folder(n);
    let at = format!("{place}{full}");
    // Reading every package takes too long for a label.
    if (!around.deep && locks.names(&at, &full)) || locks.has(&at, &full, &e.path) {
        return Some(Rule::Package(Time::of(e), at));
    }
    if let Some(name) = npm_leftover(&e.path).map(|n| folder(&n))
        && locks.had(&format!("{place}{name}"), &name, &e.path)
    {
        return Some(Rule::Package(Time::of(e), format!("{place}{name}")));
    }
    if scope.is_some() {
        return None;
    }
    match n {
        ".bin" => Some(BIN),
        ".cache" | ".vite" | ".vite-temp" | ".vitest-cache" | ".astro" => {
            Some(Rule::Web(Web::Inside))
        }
        ".prisma" => Some(Rule::Files(&[
            "js", "mjs", "cjs", "ts", "map", "json", "node", "wasm", "prisma",
        ])),
        ".pnpm" | ".store" => Some(Rule::Store(0)),
        _ => None,
    }
}

/// `.pnpm/left@1.0.0/node_modules/left`, and `.store/left-npm-1.0.0-hash/package`.
fn store(depth: u8, e: &Entry, around: &Around) -> Option<Rule> {
    let n = &*e.name;
    let locks = around.locks.as_ref()?;
    if !e.folder {
        return matches!((depth, n), (0, "lock.yaml")).then_some(Rule::Files(&[]));
    }
    match depth {
        // Links to everything, for packages that don't say what they need.
        0 if n == "node_modules" => Some(Rule::Store(2)),
        0 => Some(Rule::Store(1)),
        1 if n == "node_modules" => Some(Rule::Store(2)),
        1 if n == "package" => {
            let name = package_name(&e.path)?;
            let found = locks.has("", &name, &e.path);
            found.then_some(Rule::Package(Time::of(e), String::new()))
        }
        2 if n.starts_with('@') => Some(Rule::Store(3)),
        2 if n == ".bin" => Some(BIN),
        2 | 3 => {
            let scope = e.path.parent().and_then(Path::file_name);
            let scope = scope.map(|s| s.to_string_lossy().to_lowercase());
            let name = match scope.filter(|_| depth == 3) {
                Some(scope) => format!("{scope}/{n}"),
                None => n.to_owned(),
            };
            let found = locks.has("", &name, &e.path);
            found.then_some(Rule::Package(Time::of(e), String::new()))
        }
        _ => None,
    }
}

fn package_name(path: &Path) -> Option<String> {
    let file = win::verbatim(&path.join("package.json"));
    let about: serde_json::Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    Some(about["name"].as_str()?.to_lowercase())
}

fn web(at: Web, e: &Entry) -> Option<Rule> {
    let n = &*e.name;
    // A hash before the ending is a tool's, even if the project has a space in its name.
    let hashed = n.rsplit('.').nth(1).is_some_and(|h| is_hex(h, 8));
    if n.contains(' ') && (e.folder || !hashed) {
        return None;
    }
    if e.folder {
        // `static/media` in Next.js, `immutable/assets` in SvelteKit, and Next.js's own
        // smaller versions of pictures.
        let up = e.path.parent().and_then(Path::file_name);
        let under = |name: &str| up.is_some_and(|u| u.eq_ignore_ascii_case(name));
        let media = (n == "media" && under("static"))
            || (n == "assets" && under("immutable"))
            || (is_hash(n) && under("images"));
        let known = matches!(
            n,
            "build"
                | "cache"
                | "server"
                | "static"
                | "types"
                | "standalone"
                | "diagnostics"
                | "dev"
                | "export"
                | "output"
                | "generated"
                | "deps"
                | "deps_temp"
                | "runs"
                | "cookies"
                | "daemon"
                | "dist"
                | "analyze"
                | "trace"
                | "client"
                | "ssr"
                | "renderer"
                | "main"
                | "preload"
                | "adapter-node"
                | "cloudflare"
                | "vercel"
        ) || numbered(n, "");
        return (known || at != Web::Top).then_some(Rule::Web(if media {
            Web::Media
        } else {
            Web::Inside
        }));
    }
    let code = matches!(
        ending(n),
        "js" | "mjs"
            | "cjs"
            | "ts"
            | "mts"
            | "cts"
            | "map"
            | "css"
            | "html"
            | "json"
            | "rsc"
            | "body"
            | "meta"
            | "mdb"
            | "lock"
            | "log"
            | "hash"
            | "pack"
            | "sst"
            | "wasm"
            | "node"
            | "tsbuildinfo"
            | "cookie"
            | "sha256"
    );
    // Without an ending, only names that the tools are known to use.
    let plain = matches!(
        n,
        "build_id"
            | "trace"
            | "trace-build"
            | "turbopack"
            | "lock"
            | "current"
            | "log"
            | "data"
            | ".tsbuildinfo"
            | ".rscinfo"
            | ".previewinfo"
            | "storage_meta"
            | "scope_meta"
            | "cachedir.tag"
            | "libquery-engine"
            | "schema-engine"
            | ".eslintcache"
            | ".prettier-cache"
    ) || n.starts_with(".cache_");
    let packed = [
        ".pack.gz",
        ".pack.old",
        ".pack.gz.old",
        ".js.gz",
        ".js.br",
        ".tar.zst",
    ];
    let stem = n.split('.').next().unwrap_or(n);
    // Turborepo keeps the connection to its server here, which no build makes again.
    let above = e.path.parent().and_then(Path::file_name);
    if at == Web::Top
        && ending(n) == "json"
        && above.is_some_and(|a| a.eq_ignore_ascii_case(".turbo"))
    {
        return None;
    }
    let fine = code
        || plain
        || packed.iter().any(|end| n.ends_with(end))
        || is_hex(stem, 16)
        || (at == Web::Media && n.split(['.', '-', '_']).skip(1).any(is_hash));
    fine.then_some(Rule::Files(&[]))
}

/// A piece of a name that only a tool would choose: letters and digits mixed.
fn is_hash(text: &str) -> bool {
    text.len() >= 8
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        && text.bytes().any(|b| b.is_ascii_digit())
        && text.bytes().any(|b| b.is_ascii_alphabetic())
}

/// Compiled code, lists and settings that Android's and Kotlin's tools write.
const GRADLE_FILES: [&str; 48] = [
    "class",
    "json",
    "dex",
    "xml",
    "jar",
    "flat",
    "sse",
    "bin",
    "so",
    "ap_",
    "pb",
    "gz",
    "dat",
    "textproto",
    "profm",
    "prof",
    "dm",
    "aar",
    "arsc",
    "pro",
    "cfg",
    "properties",
    "len",
    "tab",
    "keystream",
    "at",
    "tab_i",
    "values",
    "s",
    "table",
    "java",
    "kt",
    "kts",
    "aidl",
    "kotlin_module",
    "proto",
    "tsv",
    "mf",
    "version",
    "list",
    "blame",
    "lock",
    "ser",
    "stub",
    "metadata",
    "o",
    "a",
    "ninja",
];

fn gradle(depth: u8, before: &str, e: &Entry, project: &Path) -> Option<Rule> {
    let n = &*e.name;
    let fine = |yes: bool| yes.then_some(Rule::Files(&[]));
    if depth == 0 {
        return match n {
            _ if !e.folder => None,
            "tmp" => Some(Rule::GradleTmp),
            "resources" => Some(Rule::Gradle(9, String::new())),
            "intermediates" => Some(Rule::Gradle(1, String::new())),
            _ => GRADLE_PARTS
                .contains(&n)
                .then_some(Rule::Files(&GRADLE_FILES)),
        };
    }
    // `resources/main` holds copies of `src/main/resources`.
    if depth == 9 {
        let from = project
            .join("src")
            .join(e.path.file_name()?)
            .join("resources");
        return e.folder.then_some(Rule::Copies(from));
    }
    if !e.folder {
        let known = matches!(
            n,
            "mapping.txt"
                | "compose-mapping.txt"
                | "compose-mapping-errors.txt"
                | "dex-renamer-state.txt"
                | "androidresources"
        );
        let counted = numbered(n, "javaresources") || n.starts_with("proguard-android");
        return fine(depth > 1 && (GRADLE_FILES.contains(&ending(n)) || known || counted));
    }
    // `intermediates/assets/debug/mergeDebugAssets`. Each task empties its own folder when
    // it runs, so nothing else lasts in there.
    let verbs = [
        "merge",
        "package",
        "process",
        "compile",
        "generate",
        "extract",
        "check",
        "bundle",
        "strip",
        "map",
        "dex",
        "desugar",
        "create",
        "write",
        "validate",
        "minify",
        "l8",
        "optimize",
        "sync",
        "transform",
        "collect",
        "parse",
        "lint",
        "expand",
        "convert",
        "compress",
        "copy",
        "prepare",
        "shrink",
        "assemble",
        "configure",
        "data",
        "sdk",
        "global",
        "redirect",
    ];
    let task = depth >= 3
        && before.len() > 3
        && verbs.iter().any(|v| n.starts_with(v))
        && n.contains(before);
    let lint = depth == 2 && before == "lint-cache" && n.contains("lint");
    if n.contains(' ') {
        return None;
    }
    let copies = depth == 1 && n == "merged-not-compiled-resources";
    Some(match task || lint || copies {
        true => Rule::Task,
        false => Rule::Gradle((depth + 1).min(8), n.to_owned()),
    })
}

fn dotnet(top: bool, e: &Entry) -> Option<Rule> {
    let n = &*e.name;
    if e.folder {
        let known = matches!(
            n,
            "debug" | "release" | "x64" | "x86" | "arm64" | "any cpu" | "staticwebassets"
        );
        return (known || (!top && !n.contains(' '))).then_some(Rule::DotNet(false));
    }
    let fine = if top {
        matches!(
            n,
            "project.assets.json" | "project.nuget.cache" | "project.packagespec.json"
        ) || [".nuget.g.props", ".nuget.g.targets", ".nuget.dgspec.json"]
            .iter()
            .any(|end| n.ends_with(end))
    } else {
        let made = [
            "dll",
            "pdb",
            "exe",
            "cache",
            "cs",
            "vb",
            "fs",
            "json",
            "props",
            "targets",
            "resources",
            "baml",
            "editorconfig",
            "xml",
            "nuspec",
            "up2date",
            "pri",
            "lib",
            "obj",
            "h",
            "tlb",
            "manifest",
            "rsp",
            "gz",
            "br",
        ];
        !n.contains(' ') && (made.contains(&ending(n)) || n.ends_with(".filelistabsolute.txt"))
    };
    fine.then_some(Rule::Files(&[]))
}

fn cache(kind: Kind, e: &Entry) -> Option<Rule> {
    let n = &*e.name;
    let fine = |yes: bool| yes.then_some(Rule::Files(&[]));
    if !e.folder {
        return fine(match kind {
            Kind::Npm => n.starts_with("_update-notifier") || n == "_lastupdatecheck",
            Kind::GradleCache => matches!(n, "cachedir.tag" | "gc.properties" | "user-id.txt"),
            Kind::GoBuild => matches!(
                n,
                "readme" | "trim.txt" | "size.txt" | "cache.log" | "testexpire.txt"
            ),
            Kind::Nuget | Kind::GoModules => false,
            _ => matches!(n, "cachedir.tag" | ".gitignore" | ".lock"),
        });
    }
    match (kind, n) {
        // Tools started with npx live in `_npx` and may be running, so it stays.
        (Kind::Npm, "_cacache") => Some(Rule::NpmDownloads),
        (Kind::Npm, "_logs") => Some(Rule::NpmLogs),
        (Kind::Npm, "_prebuilds") => Some(Rule::Files(&["gz"])),
        (Kind::Pip, "http" | "http-v2") => Some(Rule::Hashes),
        (Kind::Pip, "wheels") => Some(Rule::PipWheels),
        (Kind::Pip, "selfcheck") => Some(Rule::Hashes),
        (Kind::Uv, _) => {
            // `git-v0` holds whole projects with their history, so it isn't one of these.
            let known = [
                "archive-v",
                "wheels-v",
                "simple-v",
                "interpreter-v",
                "sdists-v",
            ];
            let known = known.iter().any(|start| numbered(n, start));
            known.then(|| Rule::Uv(u8::from(!n.starts_with("archive-v"))))
        }
        (Kind::CargoDownloads, "cache" | "index") => Some(Rule::Crates(0)),
        (Kind::CargoDownloads, "src") => Some(Rule::CrateSources(0)),
        // One folder for each version of Gradle, and some that they share.
        (Kind::GradleCache, _) if numbered(n, "modules-") => Some(Rule::GradleModules(0)),
        (Kind::GradleCache, _) => {
            let shared = ["jars-", "transforms-", "build-cache-", "journal-", "files-"];
            (n.starts_with(|c: char| c.is_ascii_digit())
                || shared.iter().any(|start| numbered(n, start)))
            .then_some(Rule::GradleStore)
        }
        (Kind::Nuget, _) => {
            // All or nothing, because a package from a folder on this PC may be the only copy.
            let versions = list(&e.path).ok()?;
            let online = |v: &Inside| v.folder && from_a_server(&v.path);
            (!versions.is_empty() && versions.iter().all(online)).then_some(Rule::NugetPackage)
        }
        // Go also keeps what its fuzz tests found here, which took time to find.
        (Kind::GoBuild, _) => (n.len() == 2 && is_hex(n, 2)).then_some(Rule::Hashes),
        (Kind::GoModules, "cache") => Some(Rule::GoDownloads),
        // Folders are named after servers, such as `github.com`.
        (Kind::GoModules, _) => n.contains('.').then_some(Rule::GoSources),
        _ => None,
    }
}

/// `archive-v0` has unpacked packages. The others hold small files that say where a
/// package came from, and the downloads themselves.
fn uv(depth: u8, e: &Entry) -> Option<Rule> {
    let n = &*e.name;
    if depth == 0 {
        return e.folder.then(|| Rule::Unpacked(Time::of(e)));
    }
    if e.folder {
        // What is unpacked to build a package is in `src`, next to what was built.
        return Some(match n {
            "src" => Rule::Unpacked(Time::of(e)),
            _ => Rule::Uv(1),
        });
    }
    let known = ["msgpack", "http", "rev", "rkyv", "whl", "lock", "gz"];
    // Small files that point at what was unpacked, as in `4.1.0-py3-none-any`.
    let wheel = n.starts_with(|c: char| c.is_ascii_digit()) && n.split('-').count() >= 4;
    (known.contains(&ending(n)) || wheel).then_some(Rule::Files(&[]))
}

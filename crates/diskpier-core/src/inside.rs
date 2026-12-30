//! What a build folder may hold, checked on the real folder.
//!
//! Anything a tool isn't known to put there belongs to the person and stays.
//! Labels use this, and clearing uses it again on the folder as it is then.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use crate::{marks, win};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cargo,
    Packages,
    /// Caches that web tools make for themselves.
    WebCache,
    /// Finished output. It can hold installers a person wants to keep.
    Output,
    Npm,
    Pip,
    Uv,
    CargoDownloads,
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

pub fn is_secret(name: &str) -> bool {
    let wide: Vec<u16> = name.encode_utf16().collect();
    marks::of_file(&wide) & marks::SECRET != 0
}

/// Build scripts unpack whole libraries here, sample keys included.
pub fn is_build_script_output(path: &Path) -> bool {
    let up = |n: usize| path.ancestors().nth(n).and_then(Path::file_name);
    up(0).is_some_and(|n| n == "out") && (2..=3).any(|n| up(n).is_some_and(|n| n == "build"))
}

/// Whether the folder looks like the tool really made it.
pub fn made_by_tool(kind: Kind, path: &Path) -> bool {
    let has = |name: &str| win::verbatim(&path.join(name)).exists();
    match kind {
        // Cargo writes this file itself, so its text shows who made the folder.
        Kind::Cargo => {
            fs::read_to_string(win::verbatim(&path.join("CACHEDIR.TAG"))).is_ok_and(|t| {
                t.starts_with("Signature: 8a477f597d28d172789f06886806bc55")
                    && t.contains("created by cargo")
            })
        }
        Kind::Npm => has("_cacache"),
        Kind::Pip => has("http-v2") || has("http") || has("wheels"),
        Kind::Uv => has("CACHEDIR.TAG"),
        Kind::CargoDownloads => has("index") && has("cache"),
        Kind::Packages | Kind::WebCache | Kind::Output => true,
    }
}

/// Names of all packages in the lock files of a project, in lower case. Too many
/// names is fine: this only has to leave out what a lock file never mentions.
fn locked(project: &Path) -> io::Result<HashSet<String>> {
    let mut names = HashSet::new();
    for file in list(project)?.iter().filter(|f| !f.folder) {
        let wide: Vec<u16> = file.name.encode_utf16().collect();
        if marks::of_file(&wide) & marks::JS_LOCK == 0 {
            continue;
        }
        let bytes = fs::read(win::verbatim(&file.path))?;
        let text = String::from_utf8_lossy(&bytes).to_lowercase();
        for word in
            text.split(|c: char| c.is_whitespace() || c.is_control() || "\"',:()".contains(c))
        {
            let word = word.rsplit_once("node_modules/").map_or(word, |w| w.1);
            let word = word.strip_prefix('/').unwrap_or(word);
            // `left@1.2.0` and `@org/left@1.2.0` both end at the last `@`.
            let end = word.rfind('@').filter(|at| *at > 0).unwrap_or(word.len());
            if !word.is_empty() {
                names.insert(word[..end].to_owned());
            }
        }
    }
    Ok(names)
}

/// npm renames a package like this for a moment, and sometimes leaves it behind:
/// `left` becomes `.left-a1B2c3D4`.
fn npm_leftover(name: &str) -> Option<&str> {
    let (name, end) = name.strip_prefix('.')?.rsplit_once('-')?;
    (end.len() == 8 && end.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(name)
}

/// A build that was cut off can leave folders such as `rustcrWT1Zj` behind.
fn rustc_leftover(name: &str) -> bool {
    ["rustc", "rmeta"].iter().any(|s| {
        name.strip_prefix(s)
            .is_some_and(|r| r.len() == 6 && r.bytes().all(|b| b.is_ascii_alphanumeric()))
    })
}

/// The kind of file people make and build tools don't.
fn personal(name: &str) -> bool {
    let end = name.rsplit_once('.').map_or("", |n| n.1);
    matches!(
        end,
        "txt"
            | "md"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "csv"
            | "ppt"
            | "pptx"
            | "pdf"
            | "jpg"
            | "jpeg"
            | "png"
            | "heic"
            | "psd"
            | "mp3"
            | "mp4"
            | "mov"
            | "zip"
            | "7z"
            | "sqlite"
            | "db"
    ) && !["license", "copyright"].iter().any(|s| name.starts_with(s))
        && !name.contains("long-type")
}

/// Things inside that the tool didn't put there. `project` is the folder that
/// holds this one, which may have been moved away from it.
pub fn yours(kind: Kind, path: &Path, project: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    if kind == Kind::Cargo {
        cargo(path, 0, &mut out)?;
        return Ok(out);
    }
    let names = if kind == Kind::Packages {
        locked(project)?
    } else {
        HashSet::new()
    };
    let known = |scope: &str, name: &str| {
        names.contains(&format!("{scope}{name}"))
            || npm_leftover(name).is_some_and(|n| names.contains(&format!("{scope}{n}")))
    };
    for e in list(path)? {
        let n = &*e.name;
        let fine = match kind {
            Kind::Packages if e.folder && n.starts_with('@') => {
                for package in list(&e.path)? {
                    if !package.link && !(package.folder && known(&format!("{n}/"), &package.name))
                    {
                        out.push(package.path);
                    }
                }
                true
            }
            // Links here point at packages kept elsewhere, and come back.
            Kind::Packages if e.folder => {
                known("", n)
                    || matches!(
                        n,
                        ".bin"
                            | ".cache"
                            | ".vite"
                            | ".vite-temp"
                            | ".vitest-cache"
                            | ".pnpm"
                            | ".prisma"
                            | ".store"
                            | ".ignored"
                            | ".astro"
                            | ".deno"
                            | ".mf"
                    )
            }
            Kind::Packages => {
                e.link
                    || matches!(
                        n,
                        ".package-lock.json"
                            | ".modules.yaml"
                            | ".yarn-integrity"
                            | ".yarn-state.yml"
                    )
                    || n.starts_with(".pnpm-workspace-state")
            }
            // Tools started with npx live in `_npx` and may be running, so it stays.
            Kind::Npm if e.folder => matches!(n, "_cacache" | "_logs" | "_prebuilds"),
            Kind::Npm => n.starts_with("_update-notifier") || n == "_lastupdatecheck",
            Kind::Pip if e.folder => matches!(n, "http" | "http-v2" | "wheels" | "selfcheck"),
            Kind::Uv if e.folder => n
                .rsplit_once("-v")
                .is_some_and(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())),
            Kind::CargoDownloads if e.folder => matches!(n, "index" | "cache" | "src"),
            Kind::Pip | Kind::Uv | Kind::CargoDownloads => {
                !e.link && matches!(n, "cachedir.tag" | ".gitignore" | ".lock")
            }
            Kind::WebCache if e.folder => {
                matches!(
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
                ) || list(&e.path)?.is_empty()
            }
            Kind::WebCache => {
                let end = n.rsplit_once('.').map_or("", |n| n.1);
                !e.link
                    && !n.contains(' ')
                    && matches!(
                        end,
                        "" | "json"
                            | "js"
                            | "mjs"
                            | "cjs"
                            | "ts"
                            | "map"
                            | "html"
                            | "css"
                            | "mdb"
                            | "log"
                            | "lock"
                            | "hash"
                            | "rsc"
                            | "body"
                            | "meta"
                    )
            }
            Kind::Output | Kind::Cargo => true,
        };
        if !fine {
            out.push(e.path);
        }
    }
    Ok(out)
}

/// People and agents do save screenshots and notes in `target`.
fn cargo(path: &Path, depth: u8, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = list(path)?;
    // Cargo 1.100 moved `deps` and `.fingerprint`, but still keeps a lock here.
    let is_profile = |entries: &[Inside]| {
        entries.iter().any(|e| match e.folder {
            true => matches!(&*e.name, ".fingerprint" | "deps"),
            false => e.name.starts_with(".cargo-") && e.name.ends_with("lock"),
        })
    };
    let profile = is_profile(&entries);
    for e in entries {
        let n = &*e.name;
        if !e.folder {
            if e.link || !cargo_file(n, profile) {
                out.push(e.path);
            }
        } else if profile && matches!(n, "examples" | "deps") {
            for f in list(&e.path)? {
                if f.folder {
                    if !rustc_leftover(&f.name) {
                        keep_unless_empty(f.path, out);
                    }
                } else if f.link
                    || personal(&f.name)
                    || (n == "examples" && !cargo_file(&f.name, true))
                {
                    out.push(f.path);
                }
            }
        } else if !profile && n == "doc" {
            out.extend(
                list(&e.path)?
                    .into_iter()
                    .filter(|f| personal(&f.name))
                    .map(|f| f.path),
            );
        } else if profile {
            if !matches!(n, "build" | ".fingerprint" | "incremental" | "nsis" | "wix") {
                keep_unless_empty(e.path, out);
            }
        } else if !matches!(n, "package" | ".tauri" | "wasm-bindgen" | "cxxbridge")
            && !n.starts_with("flycheck")
        {
            // Profiles such as `debug`, or a target such as `x86_64-pc-windows-msvc`
            // with profiles inside.
            let inner = list(&e.path)?;
            let mut leads_to_profile = is_profile(&inner);
            for i in inner.iter().filter(|i| i.folder) {
                leads_to_profile = leads_to_profile || is_profile(&list(&i.path)?);
            }
            if depth < 3 && leads_to_profile {
                cargo(&e.path, depth + 1, out)?;
            } else {
                keep_unless_empty(e.path, out);
            }
        }
    }
    Ok(())
}

fn keep_unless_empty(path: PathBuf, out: &mut Vec<PathBuf>) {
    // If it can't be listed, it may hold something.
    if list(&path).map_or(true, |inside| !inside.is_empty()) {
        out.push(path);
    }
}

fn cargo_file(name: &str, profile: bool) -> bool {
    matches!(
        name,
        "cachedir.tag"
            | ".rustc_info.json"
            | ".rustdoc_fingerprint.json"
            | ".future-incompat-report.json"
    ) || (name.starts_with(".cargo-") && name.ends_with("lock"))
        || (profile
            && matches!(
                name.rsplit_once('.').map(|n| n.1),
                Some("exe" | "pdb" | "dll" | "lib" | "rlib" | "d" | "exp" | "rmeta" | "ilk")
            ))
}

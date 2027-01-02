//! Which packages a website project's lock files name, and whether a folder is one of
//! them. A word that only appears somewhere in a lock file proves nothing.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{inside, marks, win};

/// What a lock file says about one package. `None` is what it doesn't say.
#[derive(Debug, PartialEq)]
struct Package {
    /// Only if it isn't the name of its folder.
    name: Option<String>,
    version: Option<String>,
}

/// Names are in lower case, like everything compared with a name on disk.
#[derive(Debug, Default)]
pub(crate) struct Locks {
    /// By place, such as `node_modules/a/node_modules/b`. npm writes it down.
    placed: HashMap<String, Vec<Package>>,
    /// By the name of the folder, for tools that don't.
    named: HashMap<String, Vec<Package>>,
    /// What npm says it put there. That can be older than what the lock file wants by now.
    installed: HashMap<String, Vec<Package>>,
}

impl Locks {
    /// `None` if the project has no lock file that DiskPier can read.
    pub fn read(project: &Path) -> io::Result<Option<Self>> {
        let mut all = Self::default();
        for file in inside::list(project)?.iter().filter(|f| !f.folder) {
            let wide: Vec<u16> = file.name.encode_utf16().collect();
            if marks::of_file(&wide) & marks::JS_LOCK == 0 {
                continue;
            }
            // A damaged file only means that less is known, so more stays.
            let Ok(text) = String::from_utf8(fs::read(win::verbatim(&file.path))?) else {
                continue;
            };
            let _ = match &*file.name {
                "yarn.lock" => all.yarn(&text),
                "pnpm-lock.yaml" => all.pnpm(&text),
                "bun.lock" => all.bun(&text),
                "package-lock.json" | "npm-shrinkwrap.json" => all.npm(&text),
                _ => None,
            };
        }
        let empty = all.placed.is_empty() && all.named.is_empty();
        Ok((!empty).then_some(all))
    }

    /// Adds the list that npm keeps in `node_modules` itself. It only counts for packages
    /// that the project's lock file names as well.
    pub fn with_installed(mut self, packages: &Path) -> Self {
        let file = win::verbatim(&packages.join(".package-lock.json"));
        let mut list = Self::default();
        if let Ok(text) = fs::read_to_string(file) {
            let _ = list.npm(&text);
        }
        self.installed = list.placed;
        self
    }

    fn npm(&mut self, text: &str) -> Option<()> {
        let lock: Value = serde_json::from_str(text).ok()?;
        if let Some(packages) = lock["packages"].as_object() {
            for (place, p) in packages {
                // A link, or a copy of a folder on this PC, doesn't come from a server.
                if !place.is_empty() && p["link"] != true && !is_local(&p["resolved"]) {
                    self.add_placed(place, &p["name"], &p["version"]);
                }
            }
            return Some(());
        }
        // Before npm 7, packages were nested the way their folders are.
        let mut left = vec![(String::new(), lock["dependencies"].as_object()?)];
        while let Some((above, list)) = left.pop() {
            for (name, p) in list {
                let place = format!("{above}node_modules/{name}");
                if !is_local(&p["version"]) {
                    let version = p["version"].as_str().unwrap_or_default();
                    match version.strip_prefix("npm:").and_then(split) {
                        Some((real, version)) => {
                            self.add_placed(&place, &real.into(), &version.into());
                        }
                        // Anything else is an address, which doesn't tell the version.
                        None if !version.starts_with(|c: char| c.is_ascii_digit()) => {
                            self.add_placed(&place, &Value::Null, &Value::Null);
                        }
                        None => self.add_placed(&place, &Value::Null, &p["version"]),
                    }
                }
                if let Some(inner) = p["dependencies"].as_object() {
                    left.push((format!("{place}/"), inner));
                }
            }
        }
        Some(())
    }

    fn add_placed(&mut self, place: &str, name: &Value, version: &Value) {
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let package = Package {
            name: text(name),
            version: text(version),
        };
        let at = self.placed.entry(place.to_lowercase()).or_default();
        at.push(package);
    }

    fn add_named(&mut self, folder: &str, name: Option<&str>, version: Option<&str>) {
        let package = Package {
            name: name.filter(|n| *n != folder).map(str::to_owned),
            version: version.map(str::to_owned),
        };
        let at = self.named.entry(folder.to_lowercase()).or_default();
        at.push(package);
    }

    /// Both forms of `yarn.lock`. Each package has a line with everything that asked for
    /// it, and its version in a line further in.
    fn yarn(&mut self, text: &str) -> Option<()> {
        let (mut asked, mut version, mut real, mut local) = (Vec::new(), None, None, false);
        for line in text.lines().chain(["end:"]) {
            if !line.starts_with([' ', '\t', '#']) && line.ends_with(':') {
                for a in asked.drain(..).filter(|_| !local) {
                    let (folder, range): (&str, &str) = a;
                    let alias = range.strip_prefix("npm:").and_then(split).map(|a| a.0);
                    if !is_path(range) {
                        self.add_named(folder, real.or(alias), version);
                    }
                }
                (version, real, local) = (None, None, false);
                let line = line.trim_end_matches(':').trim_matches('"');
                asked = line.split(", ").filter_map(split_loose).collect();
            } else if let Some((key, value)) =
                // Further in are the packages it needs, which can have any name.
                (line.strip_prefix("  ").filter(|l| !l.starts_with(' ')))
                        .and_then(|l| l.split_once([' ', ':']))
            {
                let value = value.trim_matches([' ', ':', '"']);
                match key.trim_matches('"') {
                    "version" => version = Some(value),
                    "resolution" => real = split_loose(value).map(|r| r.0),
                    "linkType" => local = value == "soft",
                    _ => {}
                }
            }
        }
        Some(())
    }

    /// The keys under `packages:`. They hold the name and the version.
    fn pnpm(&mut self, text: &str) -> Option<()> {
        let mut here = false;
        for line in text.lines() {
            if !line.starts_with(' ') && !line.trim().is_empty() {
                here = line.trim_end() == "packages:";
                continue;
            }
            let key = line.strip_prefix("  ").filter(|k| !k.starts_with(' '));
            let Some(key) = key.filter(|_| here).and_then(|k| k.rsplit_once(':')) else {
                continue;
            };
            let key = key.0.trim_matches(['\'', '"']).trim_start_matches('/');
            let key = key.split('(').next().unwrap_or(key);
            // Older files have `left/1.0.0` and `@org/left/1.0.0_peers`.
            let parts = if key.starts_with('@') { 1 } else { 0 };
            let old = key.match_indices('/').nth(parts);
            let found = match old {
                Some((at, _)) => Some((&key[..at], &key[at + 1..])),
                None => split_loose(key),
            };
            if let Some((name, version)) = found.filter(|f| !is_path(f.1)) {
                let version = version.split('_').next();
                let number = version.filter(|v| v.starts_with(|c: char| c.is_ascii_digit()));
                self.add_named(name, None, number);
            }
        }
        Some(())
    }

    /// `"packages": { "left": ["left@1.0.0", …], "a/left": ["left@2.0.0", …] }`
    fn bun(&mut self, text: &str) -> Option<()> {
        let lock: Value = serde_json::from_str(&without_last_commas(text)).ok()?;
        for (place, p) in lock["packages"].as_object()? {
            let (name, version) = p[0].as_str().and_then(split_loose)?;
            if is_path(version) {
                continue;
            }
            let (above, last) = place.rsplit_once('/').unwrap_or(("", place));
            let scope = above.rsplit('/').next().filter(|s| s.starts_with('@'));
            let folder = scope.map_or(last.to_owned(), |s| format!("{s}/{last}"));
            let number = Some(version).filter(|v| v.starts_with(|c: char| c.is_ascii_digit()));
            self.add_named(&folder, Some(name), number);
        }
        Some(())
    }

    /// Whether `path` holds the package that belongs at `place`, going by its own
    /// `package.json`. `folder` is its name with the scope, if it has one.
    pub fn has(&self, place: &str, folder: &str, path: &Path) -> bool {
        if !self.names(place, folder) {
            return false;
        }
        let all = [&self.placed, &self.installed].map(|m| m.get(place));
        let all = all.into_iter().chain([self.named.get(folder)]);
        let mut listed = all.flatten().flatten();
        let Some((name, version)) = identity(path) else {
            return false;
        };
        listed.any(|p| {
            let wanted = p.name.as_deref().unwrap_or(folder);
            name.eq_ignore_ascii_case(wanted) && p.version.as_ref().is_none_or(|v| *v == version)
        })
    }

    /// The same for a folder that npm gave another name for a moment, when it may hold the
    /// version from before.
    pub fn had(&self, place: &str, folder: &str, path: &Path) -> bool {
        self.names(place, folder)
            && identity(path).is_some_and(|(name, _)| name.eq_ignore_ascii_case(folder))
    }

    /// Whether the project asks for a package there. That alone doesn't tell whether it
    /// is what lies there.
    pub fn names(&self, place: &str, folder: &str) -> bool {
        self.placed.contains_key(place) || self.named.contains_key(folder)
    }
}

/// The name and version that a package gives itself.
fn identity(path: &Path) -> Option<(String, String)> {
    let file: PathBuf = win::verbatim(&path.join("package.json"));
    let about: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let text = |key: &str| about[key].as_str().map(str::to_owned);
    Some((text("name")?, text("version")?))
}

/// `left@1.0.0` and `@org/left@1.0.0`, without a range.
fn split(text: &str) -> Option<(&str, &str)> {
    let at = text.rfind('@').filter(|at| *at > 0)?;
    Some((&text[..at], &text[at + 1..]))
}

/// The same when more can follow, as in `left@npm:right@^1.0.0`.
fn split_loose(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_matches(['"', ' ']);
    let at = text.get(1..)?.find('@')? + 1;
    Some((&text[..at], &text[at + 1..]))
}

fn is_path(text: &str) -> bool {
    ["file:", "link:", "portal:", "workspace:"]
        .iter()
        .any(|p| text.starts_with(p))
}

fn is_local(value: &Value) -> bool {
    value.as_str().is_some_and(is_path)
}

/// Bun leaves a comma after the last entry of a list, which JSON doesn't allow.
fn without_last_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut quoted, mut escaped) = (false, false);
    for (at, c) in text.char_indices() {
        if quoted {
            (quoted, escaped) = (escaped || c != '"', !escaped && c == '\\');
        } else if c == '"' {
            quoted = true;
        } else if c == ',' && text[at + 1..].trim_start().starts_with(['}', ']']) {
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, text: &str) -> Option<Locks> {
        let folder = std::env::temp_dir().join(format!("diskpier-lock-{}", std::process::id()));
        let folder = folder
            .join(name.replace('.', "-"))
            .join(text.len().to_string());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), text).unwrap();
        let locks = Locks::read(&folder).unwrap();
        fs::remove_dir_all(folder).unwrap();
        locks
    }
    fn package(name: &str, version: &str) -> tempdir::Dir {
        let dir = tempdir::Dir::new();
        let about = format!(r#"{{"name":"{name}","version":"{version}"}}"#);
        fs::write(dir.0.join("package.json"), about).unwrap();
        dir
    }
    mod tempdir {
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                static NEXT: AtomicU32 = AtomicU32::new(0);
                let n = NEXT.fetch_add(1, Relaxed);
                let name = format!("diskpier-package-{}-{n}", std::process::id());
                let path = std::env::temp_dir().join(name);
                std::fs::create_dir(&path).unwrap();
                Self(path)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn reads_what_each_tool_writes() {
        let npm = r#"{"lockfileVersion":3,"packages":{"":{"name":"app"},
            "node_modules/left":{"version":"1.0.0"},
            "node_modules/@org/right":{"version":"2.0.0"},
            "node_modules/other":{"name":"real","version":"3.0.0"},
            "node_modules/mine":{"resolved":"packages/mine","link":true},
            "node_modules/copy":{"resolved":"file:../copy","version":"1.0.0"}}}"#;
        let old = r#"{"dependencies":{"left":{"version":"1.0.0"},"@org/right":{"version":"2.0.0"},
            "other":{"version":"npm:real@3.0.0"},"copy":{"version":"file:../copy"}}}"#;
        let yarn = "# yarn lockfile v1\n\nleft@^1.0.0, left@~1.0:\n  version \"1.0.0\"\n  dependencies:\n    notes \"^1\"\n\n\"@org/right@^2\":\n  version \"2.0.0\"\n\n\"other@npm:real@^3\":\n  version \"3.0.0\"\n\n\"copy@file:../copy\":\n  version \"1.0.0\"\n";
        let berry = "__metadata:\n  version: 8\n\n\"left@npm:^1.0.0\":\n  version: 1.0.0\n  resolution: \"left@npm:1.0.0\"\n  linkType: hard\n\n\"@org/right@npm:^2\":\n  version: 2.0.0\n  resolution: \"@org/right@npm:2.0.0\"\n\n\"other@npm:real@^3\":\n  version: 3.0.0\n  resolution: \"real@npm:3.0.0\"\n\n\"mine@workspace:mine\":\n  version: 0.0.0-use.local\n  resolution: \"mine@workspace:mine\"\n  linkType: soft\n";
        let pnpm = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      notes:\n        specifier: ^1\n\npackages:\n\n  left@1.0.0:\n    resolution: {integrity: x}\n\n  '@org/right@2.0.0':\n    resolution: {integrity: x}\n\n  'copy@file:../copy':\n    resolution: {directory: x}\n\nsnapshots:\n\n  notes@1.0.0: {}\n";
        let pnpm_old = "packages:\n\n  /left/1.0.0:\n    dev: true\n\n  /@org/right/2.0.0_react@18.0.0:\n    dev: true\n";
        let bun = r#"{"lockfileVersion":1,"packages":{
            "left":["left@1.0.0","",{},"sha"],"a/@org/right":["@org/right@2.0.0","",{},"x,]"],
            "other":["real@3.0.0","",{},"sha"],"mine":["mine@workspace:mine"],}}"#;
        let (left, right) = (package("left", "1.0.0"), package("@org/right", "2.0.0"));
        let (real, late) = (package("real", "3.0.0"), package("left", "9.0.0"));
        let (notes, nameless) = (package("notes", "1.0.0"), package("", "1.0.0"));
        for (file, text) in [
            ("package-lock.json", npm),
            ("npm-shrinkwrap.json", old),
            ("yarn.lock", yarn),
            ("yarn.lock", berry),
            ("pnpm-lock.yaml", pnpm),
            ("pnpm-lock.yaml", pnpm_old),
            ("bun.lock", bun),
        ] {
            let l = read(file, text).unwrap_or_else(|| panic!("{text}"));
            let has = |name: &str, path: &Path| l.has(&format!("node_modules/{name}"), name, path);
            assert!(has("left", &left.0), "{file} {l:?}");
            assert!(has("@org/right", &right.0), "{file} {l:?}");
            assert!(file.starts_with("pnpm") || has("other", &real.0), "{l:?}");
            // Another version, another package, or none at all in that folder.
            assert!(!has("left", &late.0) && l.had("node_modules/left", "left", &late.0));
            assert!(!has("left", &notes.0) && !has("left", &nameless.0));
            assert!(!has("left", Path::new(r"C:\there is nothing here")));
            // Words that appear, but not as a package that comes from a server.
            for name in ["notes", "mine", "copy", "version", "app", "dependencies"] {
                let own = package(name, "1.0.0");
                assert!(!has(name, &own.0), "{file}: {name}");
            }
        }
    }

    #[test]
    fn an_older_version_counts_if_npm_says_it_put_it_there() {
        let dir = tempdir::Dir::new();
        let list = |names: &[&str]| {
            let all = names
                .iter()
                .map(|n| format!(r#""node_modules/{n}":{{"version":"1.0.0"}}"#));
            format!(
                r#"{{"packages":{{{}}}}}"#,
                all.collect::<Vec<_>>().join(",")
            )
        };
        fs::write(dir.0.join(".package-lock.json"), list(&["left", "notes"])).unwrap();
        let wanted = r#"{"packages":{"node_modules/left":{"version":"2.0.0"}}}"#;
        let l = read("package-lock.json", wanted).unwrap();
        let (left, notes) = (package("left", "1.0.0"), package("notes", "1.0.0"));
        assert!(!l.has("node_modules/left", "left", &left.0));
        let l = l.with_installed(&dir.0);
        assert!(l.has("node_modules/left", "left", &left.0));
        // The project doesn't ask for this one any more, so nothing would bring it back.
        assert!(!l.has("node_modules/notes", "notes", &notes.0));
    }

    #[test]
    fn damaged_and_unknown_lock_files_name_nothing() {
        for (file, text) in [
            ("package-lock.json", ""),
            ("package-lock.json", r#"{"packages":{"node_modules/left":"#),
            ("package-lock.json", "[1]"),
            ("package-lock.json", r#"{"packages":{}}"#),
            ("yarn.lock", "left\n"),
            ("pnpm-lock.yaml", "left@1.0.0:\n"),
            ("bun.lock", "{"),
            ("bun.lock", r#"{"packages":{"left":[]}}"#),
            ("bun.lockb", "left@1.0.0"),
        ] {
            assert!(read(file, text).is_none(), "{file}: {text}");
        }
        // One file that can be read is enough.
        assert!(Locks::read(Path::new(r"C:\there is nothing here")).is_err());
    }
}

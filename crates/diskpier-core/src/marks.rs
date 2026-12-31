//! Telling file names, noted while scanning so labels don't need a second look.

pub const CACHE_TAG: u16 = 1;
pub const RUSTC_INFO: u16 = 1 << 1;
pub const CARGO_TOML: u16 = 1 << 2;
pub const PACKAGE_JSON: u16 = 1 << 3;
pub const JS_LOCK: u16 = 1 << 4;
/// A `.git` folder, or the `.git` file a worktree has.
pub const GIT: u16 = 1 << 5;
/// A `build.gradle`, in either language.
pub const GRADLE: u16 = 1 << 6;
/// A name often used for keys and passwords.
pub const SECRET: u16 = 1 << 7;
/// Windows refused to list this folder.
pub const UNREADABLE: u16 = 1 << 8;
/// Files here are wholly or partly in the cloud.
pub const CLOUD: u16 = 1 << 9;
pub const DOTNET: u16 = 1 << 10;

fn lower<'a>(name: &[u16], buffer: &'a mut [u8; 32]) -> Option<&'a [u8]> {
    let out = buffer.get_mut(..name.len())?;
    for (to, from) in out.iter_mut().zip(name) {
        *to = u8::try_from(*from)
            .ok()
            .filter(u8::is_ascii)?
            .to_ascii_lowercase();
    }
    Some(out)
}

pub(crate) fn of_folder(name: &[u16]) -> u16 {
    if lower(name, &mut [0; 32]) == Some(b".git") {
        GIT
    } else {
        0
    }
}

pub(crate) fn of_file(name: &[u16]) -> u16 {
    let mut buffer = [0; 32];
    let whole = match lower(name, &mut buffer) {
        Some(b"cachedir.tag") => CACHE_TAG,
        Some(b".rustc_info.json") => RUSTC_INFO,
        Some(b"cargo.toml") => CARGO_TOML,
        Some(b"package.json") => PACKAGE_JSON,
        Some(
            b"package-lock.json"
            | b"npm-shrinkwrap.json"
            | b"yarn.lock"
            | b"pnpm-lock.yaml"
            | b"bun.lock"
            | b"bun.lockb",
        ) => JS_LOCK,
        Some(b".git") => GIT,
        Some(b"build.gradle" | b"build.gradle.kts") => GRADLE,
        Some(b".env" | b"id_rsa" | b"id_ed25519") => SECRET,
        Some(n) if n.starts_with(b".env.") && !n.ends_with(b"example") => SECRET,
        _ => 0,
    };
    if whole != 0 {
        return whole;
    }
    let dot = name
        .iter()
        .rposition(|c| *c == 46)
        .map_or(name.len(), |d| d + 1);
    match lower(&name[dot..], &mut buffer) {
        Some(b"pem" | b"pfx" | b"p12" | b"key" | b"keystore" | b"jks" | b"kdbx") => SECRET,
        Some(b"csproj" | b"fsproj" | b"vbproj") => DOTNET,
        _ => 0,
    }
}

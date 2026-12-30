//! Starting with Windows, for this Windows user only.

use std::{env, ffi::OsString, io};

use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

/// Starts DiskPier without its window.
pub const FLAG: &str = "--tray";
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "DiskPier";

fn missing(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound
}

fn command() -> io::Result<OsString> {
    let mut command = OsString::from("\"");
    command.push(env::current_exe()?);
    command.push(format!("\" {FLAG}"));
    Ok(command)
}

/// Whether this copy starts with Windows. An entry of another copy doesn't count.
pub fn is_on() -> bool {
    let value: io::Result<OsString> = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(KEY)
        .and_then(|k| k.get_value(NAME));
    value.is_ok_and(|v| command().is_ok_and(|c| v == c))
}

pub fn set(on: bool) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if on {
        return user.create_subkey(KEY)?.0.set_value(NAME, &command()?);
    }
    let gone = user
        .open_subkey_with_flags(KEY, KEY_SET_VALUE)
        .and_then(|k| k.delete_value(NAME));
    match gone {
        Err(e) if !missing(&e) => Err(e),
        _ => Ok(()),
    }
}

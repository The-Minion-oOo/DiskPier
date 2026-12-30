//! The few Windows calls clearing needs. All unsafe code in this crate lives here.

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io,
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};

use diskpier_core::verbatim;
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Security::{
        GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType,
        TokenElevationTypeFull,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_ID_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    },
    System::{
        Diagnostics::Debug::ReadProcessMemory,
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_BASIC_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW,
        },
    },
};

/// Tells one folder from every other, even after it is renamed or replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    drive: u64,
    id: [u8; 16],
}

impl Identity {
    /// For the note on disk.
    pub fn text(&self) -> String {
        format!("{:016x}{:032x}", self.drive, u128::from_be_bytes(self.id))
    }
    pub fn from_text(text: &str) -> Option<Self> {
        let (drive, id) = text.split_at_checked(16).filter(|_| text.len() == 48)?;
        Some(Self {
            drive: u64::from_str_radix(drive, 16).ok()?,
            id: u128::from_str_radix(id, 16).ok()?.to_be_bytes(),
        })
    }
    pub fn drive(&self) -> u64 {
        self.drive
    }
}

/// Looks at the folder itself. A link is never followed.
pub fn identity(path: &Path) -> io::Result<Identity> {
    let file: File = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(verbatim(path))?;
    // SAFETY: the struct is plain numbers, so all zeroes is valid. The handle is open for
    // the whole call and the size matches the struct.
    let (ok, info) = unsafe {
        let mut info: FILE_ID_INFO = std::mem::zeroed();
        let ok = GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        );
        (ok, info)
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Identity {
        drive: info.VolumeSerialNumber,
        id: info.FileId.Identifier,
    })
}

/// Opens a folder so that it stays where it is until the file is dropped. Windows
/// renames no folder that has something open in it, so the ones above it stay too.
/// Fails if the path leads through a link.
pub fn hold(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(verbatim(path))?;
    let real = fs::canonicalize(verbatim(path))?;
    if !real
        .as_os_str()
        .eq_ignore_ascii_case(verbatim(path).as_os_str())
    {
        return Err(io::Error::other(format!(
            "{} now leads somewhere else",
            path.display()
        )));
    }
    Ok(file)
}

/// Whether someone chose "Run as administrator". `false` where Windows has no such
/// choice, because User Account Control is off.
pub fn is_administrator() -> bool {
    // SAFETY: the token is checked before use and closed by `Handle`, and `kind` is as
    // large as the size given.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = Handle(token);
        let (mut kind, mut length): (TOKEN_ELEVATION_TYPE, u32) = (0, 0);
        let ok = GetTokenInformation(
            token.0,
            TokenElevationType,
            (&raw mut kind).cast(),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut length,
        );
        ok != 0 && kind == TokenElevationTypeFull
    }
}

/// Moves a file or folder on the same drive. Never replaces anything, and never
/// turns into a copy.
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let wide =
        |p: &Path| -> Vec<u16> { verbatim(p).as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both paths are zero-terminated and outlive the call.
    match unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: only made from handles that opened successfully, and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Program {
    pub file: PathBuf,
    /// The folder it is working in, if Windows will say.
    pub folder: Option<PathBuf>,
    /// How it was started, if Windows will say.
    pub command: Option<String>,
}

/// All other running programs that this user may ask about.
pub fn running_programs() -> io::Result<Vec<Program>> {
    let mut out = Vec::new();
    // SAFETY: `entry` has its size set as Windows requires, `name` is passed with its true
    // length, and every handle is checked before use and closed by `Handle`.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let list = Handle(raw);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(list.0, &mut entry);
        let mut name = vec![0u16; 32 * 1024];
        while more != 0 {
            let id = entry.th32ProcessID;
            let open = |access| {
                Some(OpenProcess(access, 0, id))
                    .filter(|h| !h.is_null())
                    .map(Handle)
            };
            if id != std::process::id()
                && let Some(process) = open(PROCESS_QUERY_LIMITED_INFORMATION)
            {
                let mut length = name.len() as u32;
                if QueryFullProcessImageNameW(process.0, 0, name.as_mut_ptr(), &mut length) != 0 {
                    let (folder, command) =
                        open(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ)
                            .and_then(|p| started_with(&p))
                            .unwrap_or_default();
                    out.push(Program {
                        file: OsString::from_wide(&name[..length as usize]).into(),
                        folder: folder.map(PathBuf::from),
                        command: command.map(|c| c.to_string_lossy().into_owned()),
                    });
                }
            }
            more = Process32NextW(list.0, &mut entry);
        }
    }
    Ok(out)
}

/// A program's working folder and command line, from the block Windows gives every
/// 64-bit process. The places in it have been the same since Windows Vista.
fn started_with(process: &Handle) -> Option<(Option<OsString>, Option<OsString>)> {
    const PARAMETERS: usize = 0x20;
    const FOLDER: usize = 0x38;
    const COMMAND: usize = 0x70;
    // SAFETY: the struct is plain numbers, so all zeroes is valid, and its size is right.
    let block = unsafe {
        let mut info: PROCESS_BASIC_INFORMATION = std::mem::zeroed();
        let size = size_of::<PROCESS_BASIC_INFORMATION>() as u32;
        let status = NtQueryInformationProcess(
            process.0,
            ProcessBasicInformation,
            (&raw mut info).cast(),
            size,
            std::ptr::null_mut(),
        );
        (status >= 0)
            .then_some(info.PebBaseAddress as usize)
            .filter(|p| *p != 0)?
    };
    let number = |at: usize| -> Option<usize> {
        let mut out = [0u8; 8];
        peek(process, at, &mut out)?;
        Some(u64::from_le_bytes(out) as usize)
    };
    let text = |at: usize| -> Option<OsString> {
        let bytes = number(at)? & 0xFFFF;
        let mut raw = vec![0u8; bytes];
        peek(process, number(at + 8)?, &mut raw)?;
        let wide: Vec<u16> = raw
            .as_chunks()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some(OsString::from_wide(&wide))
    };
    let parameters = number(block + PARAMETERS)?;
    Some((text(parameters + FOLDER), text(parameters + COMMAND)))
}

/// Copies memory out of another process. A wrong address is an error, not a crash.
fn peek(process: &Handle, at: usize, out: &mut [u8]) -> Option<()> {
    let mut done = 0;
    // SAFETY: `out` is writable for exactly the length given, and Windows checks `at`.
    let ok = unsafe {
        ReadProcessMemory(
            process.0,
            at as *const _,
            out.as_mut_ptr().cast(),
            out.len(),
            &mut done,
        )
    };
    (ok != 0 && done == out.len()).then_some(())
}

/// A file's number on its drive, how many names it has, and its size.
pub fn names_of(path: &Path) -> io::Result<(u64, u32, u64)> {
    let file: File = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(verbatim(path))?;
    // SAFETY: the struct is plain numbers, so all zeroes is valid, and the handle is open.
    let (ok, info) = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        (
            GetFileInformationByHandle(file.as_raw_handle(), &mut info),
            info,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let join = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
    Ok((
        join(info.nFileIndexHigh, info.nFileIndexLow),
        info.nNumberOfLinks,
        join(info.nFileSizeHigh, info.nFileSizeLow),
    ))
}

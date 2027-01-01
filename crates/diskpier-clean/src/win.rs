//! The few Windows calls clearing needs. All unsafe code in this crate lives here.

use std::{
    env,
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions},
    io,
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use diskpier_core::{save::patient, verbatim};
use windows_sys::Wdk::{
    Foundation::OBJECT_ATTRIBUTES,
    Storage::FileSystem::{FILE_STAT_INFORMATION, FileStatInformation, NtQueryInformationByName},
    System::Threading::{
        NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation,
        ProcessWow64Information,
    },
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_DIR_NOT_EMPTY, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER,
        ERROR_NO_MORE_FILES, ERROR_NOT_SUPPORTED, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
        OBJ_CASE_INSENSITIVE, UNICODE_STRING,
    },
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
        FileDispositionInfoEx, FileIdInfo, GetCompressedFileSizeW, GetFileInformationByHandle,
        GetFileInformationByHandleEx, MOVEFILE_WRITE_THROUGH, MoveFileExW, SYNCHRONIZE,
        SetFileInformationByHandle,
    },
    System::{
        Diagnostics::Debug::ReadProcessMemory,
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        IO::IO_STATUS_BLOCK,
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_BASIC_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW,
        },
    },
};

use crate::busy;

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
    identity_of(&file)
}

pub fn identity_of(file: &File) -> io::Result<Identity> {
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

/// What tells one file from another with the same name.
#[derive(Debug, Clone, Copy)]
pub struct About {
    /// Zero if it isn't known.
    pub id: u64,
    pub created: i64,
    pub written: i64,
    pub size: u64,
    /// What it takes on the drive. Zero if it isn't known.
    pub space: u64,
    attributes: u32,
    /// How many names it has. Zero if it isn't known.
    names: u32,
}

impl About {
    pub fn is_folder(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }
    pub fn is_link(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    /// Whether an open file is the one that was listed. A list can be behind for a file that
    /// was written to under another name, and that name keeps what was written.
    pub fn is_still(&self, listed: &Self) -> bool {
        let same = (self.id, self.is_folder(), self.is_link())
            == (listed.id, listed.is_folder(), listed.is_link());
        let as_it_was = (self.created, self.written, self.size)
            == (listed.created, listed.written, listed.size);
        same && (as_it_was || self.is_folder() || self.names > 1)
    }
}

impl From<&Metadata> for About {
    fn from(meta: &Metadata) -> Self {
        Self {
            id: 0,
            created: meta.creation_time() as i64,
            written: meta.last_write_time() as i64,
            size: meta.len(),
            space: 0,
            attributes: meta.file_attributes(),
            names: 0,
        }
    }
}

/// One name in a folder.
pub struct Listed {
    pub name: OsString,
    pub about: About,
    /// A link, or a junction, and not only a file that is kept in an unusual way.
    leads_away: bool,
}

impl Listed {
    pub fn is_real_folder(&self) -> bool {
        self.about.is_folder() && !self.leads_away
    }
}

/// Everything right inside a folder.
pub fn list(folder: &Path) -> io::Result<Vec<Listed>> {
    /// Set in the tag of links and junctions.
    const LEADS_AWAY: u32 = 0x2000_0000;
    let wide: Vec<u16> = (verbatim(folder).as_os_str().encode_wide())
        .chain([0])
        .collect();
    let (mut out, mut buffer) = (Vec::new(), vec![0u64; 8 * 1024]);
    let add = &mut |e: diskpier_core::Entry| {
        let about = About {
            id: e.id,
            created: e.created,
            written: e.written,
            size: e.size,
            space: e.allocated,
            attributes: e.attributes,
            names: 0,
        };
        out.push(Listed {
            name: OsString::from_wide(e.name),
            leads_away: about.is_link() && e.reparse_tag & LEADS_AWAY != 0,
            about,
        });
    };
    diskpier_core::list(&wide, &mut buffer, add)
        .map_err(|code| io::Error::from_raw_os_error(code as i32))?;
    Ok(out)
}

/// Opens a file, a folder or a link itself. Until it's closed, nobody can write to the file
/// or move it away. Fails if somebody is writing to it.
pub fn open_to_delete(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(verbatim(path))
}

pub fn about(file: &File) -> io::Result<About> {
    // SAFETY: the struct is plain numbers, so all zeroes is valid, and the handle is open.
    let (ok, info) = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let ok = GetFileInformationByHandle(file.as_raw_handle(), &mut info);
        (ok, info)
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let long = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
    let time = |t: FILETIME| long(t.dwHighDateTime, t.dwLowDateTime) as i64;
    Ok(About {
        id: long(info.nFileIndexHigh, info.nFileIndexLow),
        created: time(info.ftCreationTime),
        written: time(info.ftLastWriteTime),
        size: long(info.nFileSizeHigh, info.nFileSizeLow),
        space: 0,
        attributes: info.dwFileAttributes,
        names: info.nNumberOfLinks,
    })
}

/// Deletes exactly what is open. Its name is free at once, and a folder has to be empty.
pub fn delete(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    match set(file, FileDispositionInfoEx, &info) {
        // Not every kind of drive knows that. Then the name is free once `file` is closed.
        Err(e)
            if [
                ERROR_INVALID_FUNCTION,
                ERROR_INVALID_PARAMETER,
                ERROR_NOT_SUPPORTED,
            ]
            .contains(&(e.raw_os_error().unwrap_or(0) as u32)) =>
        {
            set(
                file,
                FileDispositionInfo,
                &FILE_DISPOSITION_INFO { DeleteFile: 1 },
            )
        }
        done => done,
    }
}

/// `info` has to be the struct that belongs to `class`.
fn set<T>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS, info: &T) -> io::Result<()> {
    let (info, size) = (std::ptr::from_ref(info).cast(), size_of::<T>() as u32);
    // SAFETY: the handle is open for the whole call, and the size is that of the struct.
    match unsafe { SetFileInformationByHandle(file.as_raw_handle(), class, info, size) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// `false` if something was put into it meanwhile.
pub fn delete_folder(folder: &File) -> io::Result<bool> {
    match patient(|| delete(folder)) {
        Err(e) if e.raw_os_error() == Some(ERROR_DIR_NOT_EMPTY as i32) => Ok(false),
        done => done.map(|()| true),
    }
}

/// What Windows would let DiskPier do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rights {
    /// The same as any program the person starts.
    Normal,
    /// An administrator's, so a mistake or a trick could reach files of Windows and of
    /// other people.
    Administrator,
    /// Windows didn't say. That counts as too many.
    Unknown,
}

impl Rights {
    /// Why nothing is cleared, or `None` if it may be.
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Normal => None,
            Self::Administrator => Some(
                "DiskPier is running as administrator, so it won't clear anything. Start it the normal way. If you did, User Account Control may be off in Windows.",
            ),
            Self::Unknown => Some(
                "Windows didn't say whether DiskPier is running as administrator, so it won't clear anything.",
            ),
        }
    }
}

/// The rights this program has now.
pub fn rights() -> Rights {
    // SAFETY: asking about this process needs no rights, and the handle isn't closed
    // because it stands for the process itself.
    rights_of(unsafe { GetCurrentProcess() })
}

/// This looks at the rights themselves. How they were given doesn't matter: without User
/// Account Control, an administrator's programs have them without being asked.
pub(crate) fn rights_of(process: HANDLE) -> Rights {
    // SAFETY: the token is checked before use and closed by `Handle`, and `info` is as
    // large as the size given.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return Rights::Unknown;
        }
        let token = Handle(token);
        let mut info: TOKEN_ELEVATION = std::mem::zeroed();
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        let mut length = 0;
        let ok = GetTokenInformation(
            token.0,
            TokenElevation,
            (&raw mut info).cast(),
            size,
            &mut length,
        );
        match (ok != 0 && length == size, info.TokenIsElevated) {
            (false, _) => Rights::Unknown,
            (true, 0) => Rights::Normal,
            (true, _) => Rights::Administrator,
        }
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

/// A running program, for as long as one check takes. It has no `Debug`, because how a
/// program was started can hold passwords. Nothing of this is stored or sent.
#[derive(Clone)]
pub struct Program {
    pub file: PathBuf,
    /// The folder it is working in. Only for programs that load files as they go.
    pub folder: Option<PathBuf>,
    /// How it was started, if it isn't part of Windows and Windows will say.
    pub command: Option<String>,
    /// It loads files as it goes, and Windows won't say from where.
    pub unclear: bool,
}

/// Parts of Windows that are started to work on files someone names.
const SHELLS: [&str; 9] = [
    "cmd",
    "powershell",
    "robocopy",
    "xcopy",
    "tar",
    "wscript",
    "cscript",
    "bash",
    "wsl",
];

/// All other programs running for this person. Services and other people's programs
/// are left out if Windows won't tell where they are.
pub fn running_programs() -> io::Result<Vec<Program>> {
    let windows = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let windows = windows.to_string_lossy().to_lowercase() + "\\";
    let own = std::process::id();
    let mut out = Vec::new();
    for (id, name) in processes()? {
        if id == own || id == 0 {
            continue;
        }
        let mut found = program(id, &name, &windows);
        // One that is just starting or ending can't say much. A moment later it can, or it
        // is gone.
        for _ in 0..5 {
            if !found.as_ref().is_some_and(|p| p.unclear) {
                break;
            }
            thread::sleep(Duration::from_millis(20));
            found = program(id, &name, &windows);
        }
        out.extend(found);
    }
    Ok(out)
}

/// `windows` is the folder of Windows itself, in lower case.
fn program(id: u32, name: &str, windows: &str) -> Option<Program> {
    let stem = name.rsplit_once('.').map_or(name, |n| n.0).to_lowercase();
    let runtime = busy::RUNTIMES.contains(&&*stem);
    // Other people's programs and services can't use what is in this person's projects
    // without being told to, and nobody here could stop them.
    let theirs = session(id).is_none() || session(id) != session(std::process::id());
    let limited = open(id, PROCESS_QUERY_LIMITED_INFORMATION);
    let Some((process, file)) = limited.and_then(|p| file_of(&p).map(|f| (p, f))) else {
        return (runtime && !theirs).then(|| Program {
            file: name.into(),
            folder: None,
            command: None,
            unclear: true,
        });
    };
    let path = file.to_string_lossy().to_lowercase();
    let quiet = path.starts_with(windows) && !SHELLS.contains(&&*stem) && !runtime;
    let folder = match runtime {
        true => open(id, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ)
            .and_then(|p| folder_of(&p)),
        false => None,
    };
    Some(Program {
        command: if quiet { None } else { command_of(&process) },
        unclear: runtime && !theirs && folder.is_none(),
        folder,
        file,
    })
}

#[cfg(test)]
pub fn folder_and_command(id: u32) -> (Option<PathBuf>, Option<String>) {
    let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ).unwrap();
    (folder_of(&process), command_of(&process))
}

/// Every process with the name of its program.
fn processes() -> io::Result<Vec<(u32, String)>> {
    let mut out = Vec::new();
    // SAFETY: `entry` has its size set as Windows requires, and the handle is checked
    // before use and closed by `Handle`.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let list = Handle(raw);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(list.0, &mut entry);
        while more != 0 {
            let name = entry
                .szExeFile
                .split(|c| *c == 0)
                .next()
                .unwrap_or_default();
            out.push((entry.th32ProcessID, String::from_utf16_lossy(name)));
            more = Process32NextW(list.0, &mut entry);
        }
        // Anything but the end of the list means that some are missing.
        let end = io::Error::last_os_error();
        if end.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
            return Err(end);
        }
    }
    Ok(out)
}

fn open(id: u32, access: u32) -> Option<Handle> {
    // SAFETY: this only asks. The handle is checked, and closed by `Handle`.
    let handle = unsafe { OpenProcess(access, 0, id) };
    (!handle.is_null()).then(|| Handle(handle))
}

/// Who a process runs for, as far as Windows tells people apart on one PC.
fn session(id: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: `session` is writable for the whole call.
    (unsafe { ProcessIdToSessionId(id, &mut session) } != 0).then_some(session)
}

fn file_of(process: &Handle) -> Option<PathBuf> {
    let mut name = vec![0u16; 32 * 1024];
    let mut length = name.len() as u32;
    // SAFETY: `name` is passed with its true length, and the handle is open.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, name.as_mut_ptr(), &mut length) };
    (ok != 0).then(|| OsString::from_wide(&name[..length as usize]).into())
}

/// Windows copies the command line out itself, so this reads no other program's memory.
fn command_of(process: &Handle) -> Option<String> {
    // At most 64 KB of text, and what describes it.
    let mut raw = vec![0u64; (64 * 1024 + 64) / 8];
    let mut length = 0;
    // SAFETY: `raw` is writable for the size given, and aligned for the struct at its start.
    let status = unsafe {
        NtQueryInformationProcess(
            process.0,
            ProcessCommandLineInformation,
            raw.as_mut_ptr().cast(),
            (raw.len() * 8) as u32,
            &mut length,
        )
    };
    if status < 0 {
        return None;
    }
    let words: Vec<u16> = (raw.iter())
        .flat_map(|w| w.to_ne_bytes())
        .collect::<Vec<u8>>()
        .as_chunks()
        .0
        .iter()
        .map(|c| u16::from_ne_bytes(*c))
        .collect();
    // The length in bytes comes first, and the text right after the struct.
    let start = size_of::<UNICODE_STRING>() / 2;
    let text = words.get(start..start + usize::from(words[0]) / 2)?;
    Some(String::from_utf16_lossy(text))
}

/// The folder a program works in. Windows has no call for that, so this reads it from
/// where every process keeps it. Microsoft doesn't describe these places, but they have
/// been the same since Windows Vista, and a wrong one only gives no answer.
fn folder_of(process: &Handle) -> Option<PathBuf> {
    let ask = |what, out: *mut core::ffi::c_void, size: usize| {
        // SAFETY: both callers pass a value that is writable for `size` bytes.
        let status = unsafe {
            NtQueryInformationProcess(process.0, what, out, size as u32, std::ptr::null_mut())
        };
        status >= 0
    };
    let number = |at: usize, size: usize| -> Option<usize> {
        let mut out = [0u8; 8];
        peek(process, at, &mut out[..size])?;
        Some(usize::from_le_bytes(out)).filter(|n| *n != 0)
    };
    // A 32-bit program has a second block with smaller numbers, and that is the real one.
    let mut small = 0usize;
    if !ask(
        ProcessWow64Information,
        (&raw mut small).cast(),
        size_of::<usize>(),
    ) {
        return None;
    }
    let (length, text) = if small != 0 {
        let parameters = number(small + 0x10, 4)?;
        (number(parameters + 0x24, 2)?, number(parameters + 0x28, 4)?)
    } else {
        // SAFETY: the struct is plain numbers and pointers, so all zeroes is valid.
        let mut info: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let size = size_of::<PROCESS_BASIC_INFORMATION>();
        if !ask(ProcessBasicInformation, (&raw mut info).cast(), size) {
            return None;
        }
        let parameters = number(info.PebBaseAddress as usize + 0x20, 8)?;
        (number(parameters + 0x38, 2)?, number(parameters + 0x40, 8)?)
    };
    let mut raw = vec![0u8; length];
    peek(process, text, &mut raw)?;
    let wide = raw.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c));
    let folder: PathBuf = OsString::from_wide(&wide.collect::<Vec<u16>>()).into();
    folder.is_absolute().then_some(folder)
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

/// What Windows knows about one file.
#[derive(Debug, Clone, Copy)]
pub struct Stat {
    /// Its number on the drive. All names of one file share it.
    pub id: i64,
    pub names: u32,
    /// What it takes up on the drive. Small, compressed and sparse files take less than
    /// their size.
    pub space: u64,
    pub size: u64,
}

/// Looks at one file. A link is never followed.
pub fn stat(path: &Path) -> io::Result<Stat> {
    let mut wide: Vec<u16> = verbatim(path)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    // Inside Windows, `\\?\` is written `\??\`.
    if wide.starts_with(&[92, 92, 63, 92]) {
        wide[1] = 63;
    }
    let bytes = ((wide.len() - 1) * 2).min(usize::from(u16::MAX) - 1) as u16;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: wide.as_mut_ptr(),
    };
    // SAFETY: the structs are plain numbers and pointers, so all zeroes is valid. What
    // they point at lives until the end of the function, and the size matches.
    let (status, info) = unsafe {
        let mut about: OBJECT_ATTRIBUTES = std::mem::zeroed();
        about.Length = size_of::<OBJECT_ATTRIBUTES>() as u32;
        about.ObjectName = &name;
        about.Attributes = OBJ_CASE_INSENSITIVE;
        let mut done: IO_STATUS_BLOCK = std::mem::zeroed();
        let mut info = FILE_STAT_INFORMATION::default();
        let size = size_of::<FILE_STAT_INFORMATION>() as u32;
        let status = NtQueryInformationByName(
            &about,
            &mut done,
            (&raw mut info).cast(),
            size,
            FileStatInformation,
        );
        (status, info)
    };
    let mut out = match status {
        0.. => Stat {
            id: info.FileId,
            names: info.NumberOfLinks,
            space: info.AllocationSize as u64,
            size: info.EndOfFile as u64,
        },
        // Not every kind of drive can do that without opening the file.
        _ => stat_open(path)?,
    };
    let attributes = match status {
        0.. => info.FileAttributes,
        _ => fs::symlink_metadata(verbatim(path))?.file_attributes(),
    };
    if attributes & (FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE) != 0 {
        let wide: Vec<u16> = verbatim(path)
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let mut high = 0;
        // SAFETY: the path ends with a zero and outlives the call.
        let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
        // The highest number possible is also what an error looks like, and then the
        // space from above is good enough.
        if low != u32::MAX {
            out.space = u64::from(high) << 32 | u64::from(low);
        }
    }
    Ok(out)
}

fn stat_open(path: &Path) -> io::Result<Stat> {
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
    let size = join(info.nFileSizeHigh, info.nFileSizeLow);
    Ok(Stat {
        id: join(info.nFileIndexHigh, info.nFileIndexLow).cast_signed(),
        names: info.nNumberOfLinks,
        // Drives hand out space in blocks, nearly always of this size.
        space: size.next_multiple_of(4096),
        size,
    })
}

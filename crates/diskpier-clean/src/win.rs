//! The few Windows calls clearing needs. All unsafe code in this crate lives here.

use std::{
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io,
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use diskpier_core::{save::patient, verbatim};
use windows_sys::Wdk::{
    Storage::FileSystem::{
        FILE_STAT_INFORMATION, FileStatInformation, NtFlushBuffersFileEx, NtQueryInformationFile,
    },
    System::Threading::{
        NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation,
        ProcessWow64Information,
    },
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_DIR_NOT_EMPTY, ERROR_FILE_NOT_FOUND, ERROR_HANDLE_EOF,
        ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_NO_MORE_FILES,
        ERROR_NOT_SUPPORTED, ERROR_SHARING_VIOLATION, HANDLE, INVALID_HANDLE_VALUE, NTSTATUS,
        RtlNtStatusToDosError, UNICODE_STRING,
    },
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    Storage::FileSystem::{
        DELETE, FILE_APPEND_DATA, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE, FILE_COMPRESSION_INFO,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_DESCRIPTOR,
        FILE_ID_DESCRIPTOR_0, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileCompressionInfo,
        FileDispositionInfo, FileDispositionInfoEx, FileIdInfo, FileIdType, FileStreamInfo,
        GetFileInformationByHandleEx, MOVEFILE_WRITE_THROUGH, MoveFileExW, OpenFileById,
        SYNCHRONIZE, SetFileInformationByHandle,
    },
    System::{
        Diagnostics::Debug::ReadProcessMemory,
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        IO::{DeviceIoControl, IO_STATUS_BLOCK},
        Ioctl::{FSCTL_READ_FILE_USN_DATA, USN_RECORD_V2},
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_BASIC_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW,
        },
    },
};

use crate::busy;

/// From `ntifs.h`. It doesn't wait for the drive.
const FLUSH_FLAGS_NO_SYNC: u32 = 2;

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

/// What tells whether something is still what a person agreed to.
#[derive(Debug, Clone, Copy)]
pub struct About {
    /// Its number on the drive. All names of one file share it.
    pub id: i64,
    pub created: i64,
    pub written: i64,
    /// When anything about it last changed. Programs that restore the other dates leave this
    /// one alone.
    pub changed: i64,
    /// Where its last change is in the drive's own journal. No program can set that. Zero if
    /// there is none about it.
    pub entry: i64,
    pub size: u64,
    /// What it takes up on the drive. Small, compressed and sparse files take less than
    /// their size.
    pub space: u64,
    attributes: u32,
    pub names: u32,
}

impl About {
    pub fn is_folder(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }
    pub fn is_link(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
}

/// Looks at a file, a folder or a link itself.
pub fn look(path: &Path) -> io::Result<About> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(verbatim(path))?;
    about(&file)
}

/// Looks at what has this number on the drive that `near` is on, whatever its name is.
pub fn look_by_id(near: &File, id: i64) -> io::Result<About> {
    let id = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id },
    };
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    // SAFETY: `near` is open and the descriptor lives for the whole call. The handle is
    // checked before anything owns it.
    let file = unsafe {
        let file = OpenFileById(
            near.as_raw_handle(),
            &id,
            FILE_READ_ATTRIBUTES,
            share,
            std::ptr::null(),
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        );
        if file == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        File::from_raw_handle(file)
    };
    about(&file)
}

/// Opens a file, a folder or a link itself. Until it's closed, nobody can write to the file
/// or move it away. Fails if somebody is writing to it.
pub fn open_to_delete(path: &Path) -> io::Result<File> {
    open_to(DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE, path)
}

fn open_to(access: u32, path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(verbatim(path))
}

/// The same for a file that may go. What a program wrote to it through memory leaves no trace
/// until Windows is told to write it out, and then only in the journal.
pub fn open_file_to_delete(path: &Path) -> io::Result<File> {
    let access = DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE | FILE_APPEND_DATA;
    let file = match open_to(access, path) {
        // A read-only file has nothing waiting.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return open_to_delete(path),
        // Somebody reads it by another name. That one keeps what is waiting.
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
            let file = open_to_delete(path)?;
            return if about(&file)?.names > 1 {
                Ok(file)
            } else {
                Err(e)
            };
        }
        file => file?,
    };
    // SAFETY: the struct is plain numbers, so all zeroes is valid. Without parameters, the
    // pointer to them can be null. The handle is open for the whole call.
    worked(unsafe {
        let mut done: IO_STATUS_BLOCK = std::mem::zeroed();
        NtFlushBuffersFileEx(
            file.as_raw_handle(),
            FLUSH_FLAGS_NO_SYNC,
            std::ptr::null(),
            0,
            &mut done,
        )
    })?;
    Ok(file)
}

/// Whether no file on that drive has this number any more. Numbers aren't used twice. If
/// Windows doesn't say so clearly, this is `false`.
pub fn is_gone(near: &File, id: i64) -> bool {
    let gone = [ERROR_INVALID_PARAMETER, ERROR_FILE_NOT_FOUND].map(|e| Some(e as i32));
    look_by_id(near, id).is_err_and(|e| gone.contains(&e.raw_os_error()))
}

fn worked(status: NTSTATUS) -> io::Result<()> {
    match status {
        0.. => Ok(()),
        // SAFETY: it only translates a number.
        _ => Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        )),
    }
}

/// Fails on a drive that can't tell whether a file was changed.
pub fn about(file: &File) -> io::Result<About> {
    let mut info = FILE_STAT_INFORMATION::default();
    // SAFETY: the structs are plain numbers, so all zeroes is valid. The handle is open for
    // the whole call, and the size is that of the struct.
    worked(unsafe {
        let mut done: IO_STATUS_BLOCK = std::mem::zeroed();
        NtQueryInformationFile(
            file.as_raw_handle(),
            &mut done,
            (&raw mut info).cast(),
            size_of::<FILE_STAT_INFORMATION>() as u32,
            FileStatInformation,
        )
    })?;
    if info.FileId == 0 || info.ChangeTime == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Windows can't tell whether files on this drive were changed",
        ));
    }
    let uneven = FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE;
    let space = match info.FileAttributes & uneven {
        0 => info.AllocationSize,
        _ => compressed(file).unwrap_or(info.AllocationSize),
    };
    Ok(About {
        id: info.FileId,
        created: info.CreationTime,
        written: info.LastWriteTime,
        changed: info.ChangeTime,
        entry: journal_entry(file),
        size: info.EndOfFile as u64,
        space: space as u64,
        attributes: info.FileAttributes,
        names: info.NumberOfLinks,
    })
}

fn compressed(file: &File) -> Option<i64> {
    let mut info = FILE_COMPRESSION_INFO::default();
    // SAFETY: the handle is open for the whole call, and the size is that of the struct.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileCompressionInfo,
            (&raw mut info).cast(),
            size_of::<FILE_COMPRESSION_INFO>() as u32,
        )
    };
    (ok != 0).then_some(info.CompressedFileSize)
}

fn journal_entry(file: &File) -> i64 {
    // Room for the record and the longest name, aligned for both.
    let mut record = [0u64; 80];
    let mut length = 0;
    // SAFETY: the handle is open for the whole call, and the size is that of `record`.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_READ_FILE_USN_DATA,
            std::ptr::null(),
            0,
            record.as_mut_ptr().cast(),
            size_of_val(&record) as u32,
            &mut length,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || (length as usize) < size_of::<USN_RECORD_V2>() {
        return 0;
    }
    // SAFETY: Windows wrote a whole record there, and `record` is aligned for it. Every
    // version but this one has to be asked for.
    unsafe { (*record.as_ptr().cast::<USN_RECORD_V2>()).Usn }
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

/// `false` if something was put into it meanwhile, or is attached to the folder itself.
pub fn delete_folder(folder: &File) -> io::Result<bool> {
    if has_streams(folder)? {
        return Ok(false);
    }
    match patient(|| delete(folder)) {
        Err(e) if e.raw_os_error() == Some(ERROR_DIR_NOT_EMPTY as i32) => Ok(false),
        done => done.map(|()| true),
    }
}

/// Whether a folder has data of its own, as in `folder:notes.txt`.
pub fn has_streams(folder: &File) -> io::Result<bool> {
    let mut info = [0u64; 8];
    // SAFETY: the handle is open for the whole call, and the size is that of `info`, which is
    // aligned for what Windows writes there.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            folder.as_raw_handle(),
            FileStreamInfo,
            info.as_mut_ptr().cast(),
            size_of_val(&info) as u32,
        )
    };
    let e = io::Error::last_os_error();
    match e.raw_os_error().unwrap_or(0) as u32 {
        _ if ok != 0 => Ok(true),
        ERROR_MORE_DATA => Ok(true),
        ERROR_HANDLE_EOF => Ok(false),
        // Not every kind of drive has them.
        ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED => Ok(false),
        _ => Err(e),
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

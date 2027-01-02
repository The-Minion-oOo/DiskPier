//! The few Windows calls the scanner needs. All unsafe code lives here.

use std::{
    ffi::{OsString, c_void},
    fs, io,
    mem::size_of,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
        ERROR_NOT_SUPPORTED, FILETIME, GetLastError, HANDLE, INVALID_HANDLE_VALUE, SYSTEMTIME,
        SetLastError,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileIdBothDirectoryInfo, GetCompressedFileSizeW, GetDiskFreeSpaceExW, GetDriveTypeW,
        GetFileInformationByHandle, GetFileInformationByHandleEx, GetLogicalDrives,
        GetVolumeInformationByHandleW, INVALID_FILE_SIZE, OPEN_EXISTING, QueryDosDeviceW,
        SYNCHRONIZE,
    },
    System::{
        Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode},
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        SystemInformation::GetLocalTime,
        Threading::{
            GetCurrentProcess, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        },
        Time::{
            FileTimeToSystemTime, GetTimeZoneInformation, SystemTimeToFileTime,
            TIME_ZONE_INFORMATION, TzSpecificLocalTimeToSystemTime,
        },
        WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
    },
};

/// One name inside a folder, as the file system reports it.
pub struct Entry<'a> {
    pub name: &'a [u16],
    pub attributes: u32,
    /// Only meaningful when the entry is a reparse point.
    pub reparse_tag: u32,
    pub size: u64,
    pub allocated: u64,
    /// When the file was created, in Windows time (100 ns steps since 1601).
    pub created: i64,
    /// When it was last written to, in the same time.
    pub written: i64,
    /// Zero when the file system has no file IDs.
    pub id: u64,
}

/// Free and total bytes on a drive.
#[derive(Debug, Clone, Copy)]
pub struct Space {
    pub total: u64,
    pub free: u64,
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful CreateFileW and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// The same path in the form Windows takes literally. Otherwise it drops a dot or
/// space at the end of a name, which can lead to a different folder.
pub fn verbatim(path: &Path) -> PathBuf {
    let text = path.as_os_str();
    let plain = text.as_encoded_bytes();
    if plain.starts_with(br"\\") || plain.get(1) != Some(&b':') {
        return path.to_owned();
    }
    let mut out = OsString::from(r"\\?\");
    out.push(text);
    out.into()
}

/// The drive's serial number, and whether it uses NTFS.
pub fn volume(path: &Path) -> io::Result<(u32, bool)> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut serial, mut name) = (0u32, [0u16; 16]);
    // SAFETY: `wide` is zero-terminated, the outputs are valid places to write to with
    // their true sizes, and the handle is only used if opening worked, then closed.
    let ok = unsafe {
        let raw = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            ptr::null_mut(),
        );
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let handle = Handle(raw);
        GetVolumeInformationByHandleW(
            handle.0,
            ptr::null_mut(),
            0,
            &mut serial,
            ptr::null_mut(),
            ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        serial,
        String::from_utf16_lossy(&name).trim_end_matches('\0') == "NTFS",
    ))
}

/// How many names a file has on its drive.
pub fn names(path: &Path) -> io::Result<u32> {
    // Only what Windows says about it is read, so another program can have it open.
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(verbatim(path))?;
    // SAFETY: the struct is plain numbers, so all zeroes is valid, and the handle is open.
    let (ok, about) = unsafe {
        let mut about: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let ok = GetFileInformationByHandle(file.as_raw_handle(), &mut about);
        (ok, about)
    };
    match ok {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(about.nNumberOfLinks),
    }
}

/// When today and each of the days before it began here, newest first, in Windows
/// time. Clock changes are taken into account.
pub fn midnights(days: usize) -> Vec<i64> {
    let ticks = |t: FILETIME| i64::from(t.dwHighDateTime) << 32 | i64::from(t.dwLowDateTime);
    // SAFETY: both structs are plain numbers, so all zeroes is valid, and every pointer
    // is to a local that outlives its call. A null time zone means this PC's own.
    unsafe {
        let mut now: SYSTEMTIME = std::mem::zeroed();
        let mut time: FILETIME = std::mem::zeroed();
        GetLocalTime(&mut now);
        (now.wHour, now.wMinute, now.wSecond, now.wMilliseconds) = (0, 0, 0, 0);
        SystemTimeToFileTime(&now, &mut time);
        let today = ticks(time);
        (0..days as i64)
            .map(|n| {
                let local = today - n * 864_000_000_000;
                let time = FILETIME {
                    dwLowDateTime: local as u32,
                    dwHighDateTime: (local >> 32) as u32,
                };
                let (mut day, mut utc) = (std::mem::zeroed(), std::mem::zeroed());
                let mut out = std::mem::zeroed();
                FileTimeToSystemTime(&time, &mut day);
                TzSpecificLocalTimeToSystemTime(ptr::null(), &day, &mut utc);
                SystemTimeToFileTime(&utc, &mut out);
                ticks(out)
            })
            .collect()
    }
}

/// Lists a folder. `path` must end with a zero. Links are opened as themselves,
/// so a link is never followed and a cloud file is never downloaded.
pub fn list(path: &[u16], buffer: &mut [u64], each: &mut dyn FnMut(Entry)) -> Result<(), u32> {
    assert_eq!(path.last(), Some(&0));
    // SAFETY: `path` is zero-terminated and outlives the call; the other pointers are null.
    let raw = unsafe {
        CreateFileW(
            path.as_ptr(),
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        // SAFETY: no arguments; reads this thread's last error.
        return Err(unsafe { GetLastError() });
    }
    let handle = Handle(raw);
    let bytes = size_of_val(buffer);
    let mut first = true;
    loop {
        // SAFETY: `buffer` is writable for `bytes` bytes and 8-byte aligned, as this class needs.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle.0,
                FileIdBothDirectoryInfo,
                buffer.as_mut_ptr().cast::<c_void>(),
                bytes as u32,
            )
        };
        if ok == 0 {
            // SAFETY: no arguments; reads this thread's last error.
            let error = unsafe { GetLastError() };
            return match error {
                ERROR_NO_MORE_FILES => Ok(()),
                ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION if first => {
                    list_simple(path, each)
                }
                _ => Err(error),
            };
        }
        first = false;
        let mut offset = 0usize;
        loop {
            // SAFETY: Windows filled the buffer with a chain of 8-byte-aligned entries; `offset`
            // only ever advances by the step Windows gave, and the name follows its entry.
            let (entry, next) = unsafe {
                let p = buffer
                    .as_ptr()
                    .cast::<u8>()
                    .add(offset)
                    .cast::<FILE_ID_BOTH_DIR_INFO>();
                let info = &*p;
                let name = std::slice::from_raw_parts(
                    ptr::addr_of!((*p).FileName).cast::<u16>(),
                    info.FileNameLength as usize / 2,
                );
                let entry = Entry {
                    name,
                    attributes: info.FileAttributes,
                    reparse_tag: info.EaSize,
                    size: info.EndOfFile.max(0) as u64,
                    allocated: info.AllocationSize.max(0) as u64,
                    created: info.CreationTime,
                    written: info.LastWriteTime,
                    id: info.FileId as u64,
                };
                (entry, info.NextEntryOffset as usize)
            };
            if entry.name != [46] && entry.name != [46, 46] {
                each(entry);
            }
            if next == 0 {
                break;
            }
            offset += next;
        }
    }
}

/// Slower listing for drives without file IDs, such as some USB sticks.
fn list_simple(path: &[u16], each: &mut dyn FnMut(Entry)) -> Result<(), u32> {
    use std::os::windows::{ffi::OsStringExt, fs::MetadataExt};
    let code = |e: io::Error| e.raw_os_error().unwrap_or(0) as u32;
    let folder = std::ffi::OsString::from_wide(&path[..path.len() - 1]);
    for item in std::fs::read_dir(folder).map_err(code)? {
        let item = item.map_err(code)?;
        let meta = item.metadata().map_err(code)?;
        let name: Vec<u16> = item.file_name().encode_wide().collect();
        each(Entry {
            name: &name,
            attributes: meta.file_attributes(),
            // The tag isn't available here, so treat every reparse point as a link.
            reparse_tag: u32::MAX,
            size: meta.file_size(),
            allocated: meta.file_size(),
            created: meta.creation_time() as i64,
            written: meta.last_write_time() as i64,
            id: 0,
        });
    }
    Ok(())
}

/// Bytes a file really uses on disk. `path` must end with a zero.
pub fn size_on_disk(path: &[u16]) -> Option<u64> {
    assert_eq!(path.last(), Some(&0));
    let mut high = 0u32;
    // SAFETY: `path` is zero-terminated and `high` is a valid place to write to.
    let (low, error) = unsafe {
        SetLastError(0);
        let low = GetCompressedFileSizeW(path.as_ptr(), &mut high);
        (low, GetLastError())
    };
    (low != INVALID_FILE_SIZE || error == 0).then_some(u64::from(high) << 32 | u64::from(low))
}

/// The letters of the disks in this PC, and of USB drives. Network, DVD and cloud drives
/// are left out.
pub fn drives() -> Vec<char> {
    // SAFETY: without it, an empty card reader could make Windows ask for a disk. The
    // earlier mode isn't wanted, which a null pointer says.
    unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, ptr::null_mut()) };
    // SAFETY: it only returns a number, one bit for each letter.
    let found = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(n, _)| found & (1 << n) != 0)
        .map(|(_, letter)| letter)
        .filter(|letter| {
            let root = [*letter as u16, ':' as u16, '\\' as u16, 0];
            // SAFETY: `root` is zero-terminated.
            let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
            matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE)
        })
        .filter(|letter| is_disk(*letter))
        // A card reader without a card has a letter too.
        .filter(|letter| space(format!("{letter}:\\").as_ref()).is_ok())
        .collect()
}

/// Google Drive and others add a letter that Windows calls a fixed drive. Only a real
/// disk has this kind of name inside Windows.
fn is_disk(letter: char) -> bool {
    let name = [letter as u16, ':' as u16, 0];
    let mut target = [0u16; 260];
    // SAFETY: `name` is zero-terminated, and the length given is that of `target`.
    let n = unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), target.len() as u32) };
    String::from_utf16_lossy(&target[..n as usize]).starts_with("\\Device\\HarddiskVolume")
}

/// Whether this is a laptop that isn't plugged in.
pub fn on_battery() -> bool {
    // SAFETY: the struct is plain numbers, so all zeroes is valid.
    let mut power: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: `power` is a valid place to write to.
    let ok = unsafe { GetSystemPowerStatus(&mut power) };
    ok != 0 && power.ACLineStatus == 0
}

/// Free and total space on the drive that holds `path`.
pub fn space(path: &Path) -> io::Result<Space> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: `wide` is zero-terminated and both outputs are valid places to write to.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), ptr::null_mut(), &mut total, &mut free) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(Space { total, free })
    }
}

/// Seconds to add to UTC to get this PC's local time right now.
pub fn local_offset() -> i64 {
    // SAFETY: the struct is plain numbers, so all zeroes is valid, and it outlives the call.
    let (kind, zone) = unsafe {
        let mut zone: TIME_ZONE_INFORMATION = std::mem::zeroed();
        (GetTimeZoneInformation(&mut zone), zone)
    };
    let extra = match kind {
        1 => zone.StandardBias,
        2 => zone.DaylightBias,
        _ => 0,
    };
    -60 * i64::from(zone.Bias + extra)
}

/// Keeps the PC responsive while a scan runs.
pub fn lower_thread_priority() {
    // SAFETY: the current-thread handle is always valid. Failing to lower it is harmless.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

/// The most memory this process has used, in bytes.
pub fn peak_memory() -> u64 {
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: the struct is plain numbers, so all zeroes is valid, and `size` matches it.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = size;
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size);
        counters.PeakWorkingSetSize as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_drive_windows_is_on() {
        let windows = std::env::var("SystemDrive").unwrap();
        let letter = windows.chars().next().unwrap();
        assert!(drives().contains(&letter) && is_disk(letter));
        assert!(!is_disk('?'));
    }
}

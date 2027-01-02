# Architecture

DiskPier is a Rust workspace with a small Tauri window. There's no JavaScript
framework, no npm project and no server.

```mermaid
flowchart LR
  page["Window<br/>HTML, CSS, JavaScript"] -- "numbers, never paths" --> app["src-tauri<br/>commands, tray, limits"]
  app -- "starts" --> child["Scan process<br/>diskpier.exe --scan"]
  child --> core["diskpier-core<br/>scan, label, history"]
  child -- "last-scan-C.json" --> app
  app --> clean["diskpier-clean<br/>check, move, delete"]
  clean -- "labels again" --> core
```

| Part | What it does | Can it delete your files? |
| --- | --- | --- |
| [crates/diskpier-core](../crates/diskpier-core) | Reads a drive, groups folders by project, labels them and keeps small snapshots to compare with | No |
| [crates/diskpier-clean](../crates/diskpier-clean) | Clears one folder at a time | Yes, and it's the only part that can |
| [src-tauri](../src-tauri) | The window, tray icon, limits, settings and notifications | Only by asking `diskpier-clean` |
| [src-tauri/ui](../src-tauri/ui) | What you see. `ask.js` matches typed questions to answers | No |

## Scanning

`scan.rs` lists folders with several threads and `GetFileInformationByHandleEx`,
which returns names, sizes and dates in batches without opening each file. A file with
several names counts once. Sizes are the space used on the drive.

The scan runs in a process of its own, and the threads that read folders have a
lower priority. It writes its result to a file and exits, so Windows gets all of its memory back.

`history.rs` keeps every snapshot for two days, one a day for 30 days and one a
week for 26 weeks. Growth is the difference between two snapshots. Until there are
older ones, the page says that it's estimated from file dates. The number of days you
choose yourself is compared the same way at the next scan. What was added on one day
always comes from file dates. If a snapshot is damaged, the one before it is used.

Every file DiskPier keeps is saved by `save.rs`. It writes a draft beside the file, waits until all
of it is on the drive, and only then gives it the real name. So a full drive or a power cut
leaves the old file.

## Clearing

`inside.rs` and `locks.rs` in `diskpier-core` hold the rules for what a tool can make again.
`diskpier-clean` uses them for the preview and again right before clearing. `plan.rs` opens each
thing that goes and asks Windows about it, on four threads while the folders are still being read.
What Windows lists for a whole folder isn't enough, because it can be out of date for a file with
several names and says nothing about the journal.

`list.rs` keeps 32 bytes for each of them: a number for its path, one for what it is, one for its
last change, and its space. What it is includes its number on the drive, its size and dates. The last
change is a time and a place in the journal. This list comes from the preview, and the check right
before clearing can only make it shorter. The note on disk has its count and sum, a number for Cargo's
marker, and what stays. The list itself is saved before the first file goes.

Each file is opened so that nobody can write to it or move it, compared with the list and deleted
through the same handle. A folder is held open until it is empty. Finishing an interrupted
clearing runs the same code with the saved list, so there is no other way to delete. A list
with a wrong checksum counts as none, and so does one without the times of the last changes.

`Gone` in `plan.rs` counts while this goes on: what the open file says about its names, its space and
its number on the drive right before one name is deleted. The result, its sections and the history all
come from there, and not from the preview. For a folder that was interrupted, the list has the number
of each file, and DiskPier asks Windows which of them don't exist any more.

For Windows, deleting one of several names changes the file. `list.rs` remembers what its own deleting
did, until the next clearing starts, so the other names can go as well.

`Session` keeps the running programs and the Git answers for all folders of one preview, so a
preview of many folders asks only once. The library itself refuses to work with administrator
rights. Practice mode has its own holding folder and history.

## The window

The page may call only the commands listed in
[build.rs](../src-tauri/build.rs) and
[capabilities/main.json](../src-tauri/capabilities/main.json). Its content
security policy blocks every network address. Text from folder names is escaped
before it becomes HTML.

The page numbers its dialogs. Rust keeps a preview, and an update waiting, until the page says
that this dialog is closed, or until the page is gone.

Only one scan, check or clearing runs at a time. If you close the window during a
clearing, it hides, finishes the folder it's on and then closes.

## Updates

`update.rs` is the only code that goes online. It uses Tauri's updater with Windows' own
TLS. It reads `latest.json` from the latest GitHub release when the window opens, at most
once a day, or when you ask. If a check fails, the next one comes after an hour at the
earliest. Practice mode and builds without an update key never go online.

`offers.rs` knows what is on offer and what is being installed. The page shows what it says and
sends back two numbers, one for its window and one for the offer. Each answer from GitHub is a new
offer, even for the same version, so a click counts only for what the page showed. Closing the window ends the
download and makes its number worthless, so a new window can't go on with it. An answer that
comes late doesn't replace a newer one.

| Limit | Value |
| --- | ---: |
| `latest.json` | below 64 kB, in 20 seconds |
| Installer | below 64 MB, in 30 minutes |
| Silence during the download | 30 seconds |
| Free space needed | 200 MB |

DiskPier downloads the installer itself, because Tauri's updater would keep everything it is sent.
Each part is counted before it is kept, and the page reads the progress from one number, so nothing
piles up if it is slow. Tauri's updater then checks the signature, and once more right before it
starts the installer.

An installer has to come from this project's releases. Its signature has to fit the public
key in [tauri.conf.json](../src-tauri/tauri.conf.json), and it also covers the version
number, so an older installer can't pass for a newer one. Before the installer starts, a
scan is stopped. A clearing, its preview, its result and putting things back are never
interrupted: the finished download waits for them.

The installer stays in the temporary folder, because it runs after DiskPier ends. `leftover.rs` notes
its version, size, checksum and time before, and right before it starts also which folder and file
that is. The next start removes only those, and only if nothing else is in the folder. If the note
doesn't say which ones, because something failed in between, the installer stays there for good.
Without an update key, DiskPier doesn't look.

Two things these checks can't do. DiskPier keeps the whole installer in memory until it has
checked it, and then writes it to your temporary folder and starts it. A program that already runs as you
could change it in between, but it could change DiskPier as well. And whoever controls the
releases page can hide a new version, though not replace it.

## The icon by the clock

With **Stay by the clock** on, closing the window ends the WebView2 processes and
leaves one Rust process. It looks at the free space every 10 minutes. With **Scan once
a day** on, it also starts a scan when the last one is a day old, no window is
open and the PC isn't on battery. `told.json` remembers which limits you've already heard about,
so each one is told once until it's no longer passed. Windows also
tells it when the taskbar turns light or dark, and the icon changes with it.

## Files

| In `%LOCALAPPDATA%\DiskPierData` | Holds |
| --- | --- |
| `last-scan-C.json` | The last scan of a drive |
| `last-scan-C.stale` | Only there while that scan is out of date, so it isn't read |
| `history\*.dph` | Compressed snapshots |
| `settings.json`, `told.json` | Settings and limits already told |
| `settings-damaged.json` | Settings that couldn't be read, if that ever happened |
| `icon.png` | The picture for notifications |
| `cleared.jsonl` | When you cleared, how much and how many places |
| `installers.json` | Only after an update, until its installer is removed |
| `clearing` | A lock, and folders that are being cleared with a note and a list for each |
| `clearing\practice` | The same and a history of its own, for practice mode |

**Start with Windows** adds one value named `DiskPier` under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. For notifications, DiskPier
registers its name and icon under `HKCU\Software\Classes\AppUserModelId`.

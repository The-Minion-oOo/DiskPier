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
`diskpier-clean` uses them for the preview and again right before clearing. `plan.rs` keeps a
number for each file that goes, made from its path, size and dates, and what isn't among
those numbers is never deleted. The note on disk has their count and sum and the list of what
stays, so finishing an interrupted clearing keeps to what was agreed.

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
sends back two numbers, one for its window and one for the offer. Closing the window ends the
download and makes its number worthless, so a new window can't go on with it. An answer that
comes late doesn't replace a newer one.

| Limit | Value |
| --- | ---: |
| `latest.json` | below 64 kB, in 20 seconds |
| Installer | below 64 MB, in 30 minutes |
| Silence during the download | 30 seconds |
| Free space needed | 200 MB |

An installer has to come from this project's releases. Its signature has to fit the public
key in [tauri.conf.json](../src-tauri/tauri.conf.json), and it also covers the version
number, so an older installer can't pass for a newer one. Before the installer starts, a
scan is stopped. A clearing, its preview, its result and putting things back are never
interrupted: the finished download waits for them.

Two things these checks can't do. The updater keeps the whole installer in memory until it has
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
| `history\*.dph` | Compressed snapshots |
| `settings.json`, `told.json` | Settings and limits already told |
| `settings-damaged.json` | Settings that couldn't be read, if that ever happened |
| `icon.png` | The picture for notifications |
| `cleared.jsonl` | When you cleared, how much and how many places |
| `clearing` | A lock, and folders that are being cleared |
| `clearing\practice` | The same and a history of its own, for practice mode |

**Start with Windows** adds one value named `DiskPier` under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. For notifications, DiskPier
registers its name and icon under `HKCU\Software\Classes\AppUserModelId`.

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
always comes from file dates.

## The window

The page may call only the commands listed in
[build.rs](../src-tauri/build.rs) and
[capabilities/main.json](../src-tauri/capabilities/main.json). Its content
security policy blocks every network address. Text from folder names is escaped
before it becomes HTML.

Only one scan, check or clearing runs at a time. If you close the window during a
clearing, it hides, finishes the folder it's on and then closes.

## Updates

`update.rs` is the only code that goes online. It uses Tauri's updater with Windows' own
TLS. It reads `latest.json` from the latest GitHub release when the window opens, at most
once a day, or when you ask. The page only learns the version number.

An installer has to come from this project's releases. Its signature has to fit the public
key in [tauri.conf.json](../src-tauri/tauri.conf.json), and it also covers the version
number, so an older installer can't pass for a newer one. Before the installer starts, a
scan is stopped and a clearing has to be finished.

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
| `icon.png` | The picture for notifications |
| `cleared.jsonl` | When you cleared, how much and how many places |
| `clearing` | A lock, and folders that are being cleared |

**Start with Windows** adds one value named `DiskPier` under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. For notifications, DiskPier
registers its name and icon under `HKCU\Software\Classes\AppUserModelId`.

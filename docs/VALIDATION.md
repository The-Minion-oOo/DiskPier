# Validation

Clearing deletes files for good, so most of my checks are about that. This page says what
I checked and what I haven't.

## Automated checks

CI on Windows runs rustfmt, Clippy with warnings denied, the Rust tests, the tests for the Ask
page, the documentation link check and the writing style check. It also looks for known
vulnerabilities in the libraries. It runs on every push and pull
request to `main`.

The Rust tests make small projects in a temporary folder and clear them. They cover:

- the person's own files inside `target`, `node_modules` and `.next`, which have to stay;
- links that lead out of a folder, or are swapped in while files go back;
-  files with two names and read-only files;
- folders that are open, being built, changed a moment ago or used by a running program;
- a crash at each step, then putting the folder back or finishing;
- labels for each kind of folder, and what happens when one sign is missing;
- limits, settings, saved scans and damaged files.

CI doesn't open the window.

## Checks on my PC

I used the release build on Windows 11 with made-up projects and checked that:

- a clear deletes what the preview lists, and notes and pictures inside `target` stay;
- closing the window during a clear lets it finish before DiskPier ends;
- after ending DiskPier during a clear, the next start offers to put the folder back, and does;
- **Stop** works at any moment of a scan;
- a scan that ends while a review is open keeps the ticks;
- with **Stay by the clock** on, closing the window leaves one small process, and a second
  start opens the window again;
- a passed limit shows one Windows notification;
- the pages fit from 360 to 1500 pixels wide, in light, dark and simulated high contrast colors;
- the installer needs no administrator rights, and uninstalling keeps the scans unless you
  choose to delete them.

I tried the update check in a test build with its own key and a small server on my PC. The
window offered a newer version and nothing else. DiskPier refused a changed download, one that
was signed for another version and one from another address. It stopped a running scan before the
installer started, and closing the window during the download installed nothing. With the setting
off, it sent no request.

I also cleared build folders of my own projects once with an earlier build. The preview promised
4,757 MB, and Windows reported 4,765 MB more free space.

I checked the labels for Gradle and Go in a read-only scan of my own projects and caches. In
each Gradle `build` folder, `outputs` was on the list of what stays.

## Not checked yet

- A power cut during a clear. I only ended the program.
- .NET, NuGet, Cursor and Grok Build folders from the real tools. Their tests only use
  made-up ones.
- Clearing real Gradle and Go folders. Only made-up ones were cleared.
- An update from a real release, because there is none yet. The test used a stand-in for the
  installer.
- A full drive, a ReFS drive and files that are only in OneDrive's cloud.
- Clearing on a drive other than `C:`.
- Narrator or another screen reader. I checked names, order and focus in the page itself.
- Starting DiskPier as administrator. It should refuse to clear then.
- Windows 10, and PCs other than mine.
- Folders used by a program that runs as administrator. DiskPier can't see all of what such a
  program uses.

Starting DiskPier within about a second after ending it in Task Manager may do nothing. Start
it again and it opens.

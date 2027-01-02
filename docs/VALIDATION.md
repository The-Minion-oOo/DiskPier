# Validation

Clearing deletes files for good, so most of my checks are about that. This page says what
I checked and what I haven't.

## Automated checks

CI on Windows runs rustfmt, Clippy with warnings denied, the Rust tests, the tests for the Ask
page, the update messages, the result of a clearing and the release files, the documentation
link check and the writing style check. It also checks the update settings and looks for known
vulnerabilities in the libraries. It runs on every push and pull request to `main`.

The Rust tests make small projects in a temporary folder and clear them. They cover:

- the person's own files inside `target`, `node_modules` and `.next`, which have to stay;
- whole Git projects, notes and pictures in 20 places across eight download caches;
- a lock file that changes between the preview and the clearing;
- old files that were moved into a package, and libraries copied beside a built program;
- links that lead out of a folder, or are swapped in while files go back;
- sparse files and read-only files;
- files with several names, in one folder, in two that are cleared together or outside of them, and
  names that come, go or change at the last moment or after a crash;
- folders that are open, being built, changed a moment ago or used by a running program;
- a crash at each step, then putting the folder back or finishing;
- files and folders that are added, changed or replaced after a crash, a second and third crash, and
  a list that is missing, damaged, from an older version or doesn't fit on the drive;
- a file that is saved, replaced or edited at each step after the preview, also with its size and dates
  restored, with all its times frozen, or through memory;
- a new or changed `CACHEDIR.TAG` in folders of Cargo and of other tools;
- eight download caches in a Git project, around one, or with files that Git gets after the preview;
- up to three Git projects around each other, of which only one has the files, one is damaged, or one
  appears after the preview, and one that has its files in another place;
- notes attached to a folder, names that no text can hold, and a file that another program reads by its
  other name;
- a program that is ended while it clears, and a download cache of which only a part can go;
- administrator rights, and Windows not saying which rights there are, with a stand-in for its
  answer;
- labels for each kind of folder, and what happens when one sign is missing;
- limits, settings, saved scans and damaged files;
- a clearing that worked although the new sizes couldn't be saved, or no space came back;
- saving when the drive is full, the last write fails, or another program has the file open;
- updates from a small server on the same PC: changed, unsigned, too big, cut off and slow
  answers, a page that is slower than the download, a click on an offer that was replaced, a window
  that closes or opens again, and a clearing that is still going on;
- old installers next to copies, empty folders and others that only look like them, one that still
  runs, and notes that are damaged, unfinished, from an older version or can't be saved.

The drive that is full is a stand-in that takes only so many bytes. CI doesn't open the window.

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

I also ended the app while it cleared made-up projects of 9,000 files, and saved new files in the
folder before I started it again:

- Before anything was deleted, **Finish clearing** was refused because of the new files, and
  **Put back** returned every file.
- After deleting had begun, **Finish clearing** deleted the rest. The new files, one that I had
  edited with its old size and date, and my notes were back in the folder, and the window named them.
- Without the list of what the preview showed, only **Put back** was offered.

I ended an earlier build while it cleared 12,000 files, once before and once during the deleting. The
current one didn't offer to finish, and put back everything that was left.

I cleared two made-up projects together that shared a 20 MB file, with another file that I also used
outside of them. The window said 70 MB cleared and 20 MB still in use elsewhere, and so did the files.
The history had the same number, also after a restart. After an interrupted clearing, in which one more
file got a name outside, the history had only the files without any name left.

While another program had the saved scan open, a clearing said that it worked and that the new
sizes weren't saved. After a restart, DiskPier showed no old sizes until the next scan.

I tried the update check in a test build with its own key and a small server on my PC. The
window offered a newer version and nothing else. DiskPier refused a changed download, one that
was signed for another version and one from another address. It stopped a running scan before the
installer started. Closing the window, **Cancel** and loading the page again all ended the
download, and nothing was installed. An update that was ready during a clearing waited until I
had closed its result. With the setting off, DiskPier sent no request. A click for an offer that
another answer had replaced was refused. The next start removed the installer that DiskPier had
noted. It left an exact copy of it, an empty folder and three more with similar names alone. The normal
build has no key yet. It opened as usual, and Settings said that it can't update itself. It left the
noted installer alone. With a note that didn't say where the installer was, a file that fitted it stayed.

I also built an installer from a clean copy of the sources and signed it with a throwaway key
that has a password. The release check accepted it. It refused the installer without a
signature, with one changed bit, signed for another version and without `latest.json`.

I also cleared build folders of my own projects once with an earlier build. The preview promised
4,757 MB, and Windows reported 4,765 MB more free space.

With the current rules, I looked at 120 build folders of my own projects and at my download
caches without clearing anything. What stays are my notes, finished apps and packages that don't
match the lock file. The labels on my drive, 399 then and 401 later, stayed the same when I made the
checks faster and again when I made clearing safer.

I checked the labels for Gradle and Go in a read-only scan of my own projects and caches. In
each Gradle `build` folder, `outputs` was on the list of what stays.

## Not checked yet

- A power cut during a clear. I only ended the program.
- .NET, NuGet, Cursor and Grok Build folders from the real tools. Their tests only use
  made-up ones.
- Clearing real Gradle and Go folders. Only made-up ones were cleared.
- An update from a real release, because there is none yet. The test used a stand-in for the
  installer. GitHub's release workflow hasn't run either.
- A drive that is really full, a ReFS drive and files that are only in OneDrive's cloud.
- Clearing on a drive other than `C:`.
- Narrator or another screen reader. I checked names, order and focus in the page itself.
- Starting DiskPier as administrator. It should refuse to clear then. Only the tests with a
  stand-in checked that.
- Windows 10, and PCs other than mine.
- Folders used by a program that runs as administrator. DiskPier can't see all of what such a
  program uses.

Starting DiskPier within about a second after ending it in Task Manager may do nothing. Start
it again and it opens.

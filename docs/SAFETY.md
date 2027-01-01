# Safety

DiskPier deletes files for good, so this page says exactly when it does that and
when it refuses.

## Labels

| Label | Meaning | Can DiskPier clear it? |
| --- | --- | --- |
| **Rebuildable** | A tool made it, and that tool can make or download it again | Yes, after you check the preview |
| **Your call** | It may be replaceable, but only you know if you still need it | No |
| **Keep** | Your own files, programs, chats, and everything DiskPier doesn't know | No |

Anything unknown is **Keep**. These are the only things that can be Rebuildable:

| What | Proof DiskPier needs |
| --- | --- |
| Rust build files, `target` | Cargo's own marker files inside, and `Cargo.toml` beside it |
| Website packages, `node_modules` | `package.json` and a lock file beside it, in a Git project that has the first and ignores the folder |
| Website build cache, such as `.next` and `.vite` | `package.json` beside it, in a Git project that has it and ignores the folder |
| Gradle build files, `build` | The folders Gradle makes inside, and `build.gradle` beside it, in a Git project that has the file and ignores the folder |
| .NET build files, `obj` | `project.assets.json` inside and a project file beside it, in a Git project that has the file and ignores the folder |
| npm, pip, uv, Rust, Gradle, NuGet and Go caches | Their usual place, and the layout the tool gives them |

These lower a folder from Rebuildable to a more careful label:

- Git tracks files in it, or can't say that it's ignored.
- There's another Git project inside. In a download cache, that project stays and the rest
  can go.
- Part of it is kept in the cloud, or it's in a synced folder such as OneDrive.
- Windows won't let DiskPier see everything inside.
- It belongs to an installed program.

**Why?** next to each folder shows the reasons for its label.

## Your files inside a build folder

People and coding agents save notes and screenshots in `target` and
`node_modules`. DiskPier has a rule for each file and folder that a tool is known to put
there. Whatever no rule explains is yours: it stays where it was, and the preview lists it
before you decide. The preview names the first five and opens the whole list on a click.

- A project with its own `.git`, `.hg`, `.svn` or `.jj` stays complete, wherever it lies in a
  build folder or cache.
- In `node_modules`, a package goes only if the lock file names it. Files that somebody added
  or changed more than an hour after the package arrived stay, and so do older files that were
  moved there later.
- In `debug` and `release` of `target`, a program or library goes only if Cargo built it. One
  that you copied there, such as an SDK's `.dll`, stays.
- In `.next` and the other website caches, only the kinds of files and folders that those tools
  write can go. The same is true for `doc`, `build` and `incremental` in `target`. Turborepo's
  `config.json` stays, because it holds the connection to its server.
- In a download cache, only folders with the layout of that tool can go. The cache folder
  itself and everything beside those folders stay.

These rules go by names, places and dates. So they can't see everything: an `.html` file you
saved in `target\doc`, or one with a tool's ending in `.next`, looks like the tool's own.
Changing a file in a package within an hour after installing it looks like part of the install.

Some things stay even though a tool made them, because they can be hard to get back:

- `outputs` and `reports` in a Gradle `build` folder. Your finished apps are there, and
  the mapping files you need to read a crash report from an old version.
- The .NET `bin` folder. Programs often keep a database or settings next to
  themselves, so all of it is **Your call**.
- What Go's fuzz tests found.
- NuGet packages that came from a folder and not from a server.

## What happens when you clear

1. The window sends Rust the numbers of the folders you chose. It can't send a
   path.
2. Rust scans and labels each folder again and shows the preview. Folders in use
   are skipped: a program inside is running, a build holds its lock, a tool such
   as Node or Java works in the project, or something changed in the last 10 minutes.
3. You choose **Clear**. The preview can be used once, and only for the folders in
   it. Closing it takes it back, and so does loading the page again.
4. DiskPier checks each folder once more. If anything would go now that the preview
   didn't show, it leaves the folder alone. Then it writes a note to disk and moves the folder
   into its own holding folder in one step. If anything has the folder open, Windows refuses and
   nothing happens.
5. It checks that it moved the folder you saw, and compares every file inside with the
   preview. Your own files go back, and so does everything that is new or changed since then. The
   project folder can't be moved or swapped for a link meanwhile.
6. It deletes the rest. This doesn't use the Recycle Bin, because the space would
   stay in use.

A download cache has several parts, and each one goes on its own. If one of them can't go, the
ones before it are gone already. DiskPier then says **Only partly deleted** and lists
what went and what is still there.

**How much space comes back:** the preview counts a file with several names only if all of its
names go. After clearing, DiskPier counts what it deleted and asks Windows for the free
space. The two can differ, because other programs use the drive meanwhile. If they differ by
a lot, it says so.

If the PC crashes or loses power halfway, DiskPier shows what was interrupted the
next time you open it. You can put a folder back if deleting hadn't begun, and
finish it otherwise. The note holds what you agreed to, so finishing deletes nothing else. If a
note is lost, DiskPier leaves the folder alone and
shows you where it is.

## What DiskPier never does

- Clear anything by itself. Limits and the daily scan only tell you.
- Follow links and junctions out of a folder.
- Ask for administrator rights. If it has them anyway, or Windows won't say, it clears nothing and
  puts nothing back. With User Account Control turned off in Windows, every program of an
  administrator has these rights, so DiskPier can't clear anything there.
- Clean the registry, uninstall programs or look for duplicates.

## Limits of these checks

- DiskPier clears folders only on the drive that holds its data, which is
  normally `C:`. Other drives can be scanned.
- A tool can be asked to build into a folder and be used by a program DiskPier
  doesn't see. The next build brings the files back, but that program may stop
  until then.
- uv can link projects to its cache instead of copying from it. DiskPier sees that
  when it's set in `UV_LINK_MODE` or your user's `uv.toml`, but not when a single
  project asks for it. Those projects need `uv sync` after you clear the uv cache.
- To see what is in use, DiskPier asks Windows what the running programs are. It can't see
  into programs that run as administrator or as another user. A tool such as Node that runs for
  you and can't be looked at counts as using the folder.
- Gradle stays in memory for hours after a build. DiskPier doesn't clear Gradle's
  downloads until it ends. `gradlew --stop` ends it at once.
  The Go caches wait for `go` and `gopls`, and NuGet's for `dotnet`, in the same way.
- Clearing a download cache means the next install needs the internet. A package
  that its author has removed can't be downloaded again.
- The deleting code is in [crates/diskpier-clean](../crates/diskpier-clean), and
  [Validation](VALIDATION.md) lists how I checked it and what I haven't tried.

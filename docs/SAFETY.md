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

- Git tracks files in it, or can't say that it's ignored. If it lies in several Git projects, one
  inside the other, DiskPier asks all of them. One that tracks a file in it, or doesn't answer, is
  enough. So is one that is set up to have its files in another place.
- It's a download cache, and it is a project with a history itself, or it lies in one and Git
  tracks files in the cache or doesn't answer. A cache doesn't have to be ignored, so a user
  folder with a few settings in Git is fine. DiskPier can't ask Mercurial, Subversion or
  Jujutsu, so a cache in such a project is **Your call**.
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
5. It checks that it moved the folder you saw. Your own files go back, and so does everything
   that is new since the preview. The project folder can't be moved or swapped for a link
   meanwhile.
6. It saves the list from the preview, and then deletes what is in it one by one. It opens each
   file so that nobody can write to it, compares it with the list and deletes exactly what it has
   open. What isn't in the list, or isn't what it was any more, goes back to where the folder was.
   So does a folder that has data attached to itself, which Windows allows but no list shows.
   This doesn't use the Recycle Bin, because the space would stay in use.

A download cache has several parts, and each one goes on its own. If one of them can't go, the
ones before it are gone already. DiskPier then says **Only partly deleted** and lists
what went and what is still there.

**How much space comes back:** the preview counts a file with several names only if all of its
names go. While it clears, DiskPier counts each file when its last name goes, and not before. So a file
that stays isn't counted, and neither is one that got another name after the preview. If deleted
files have other names elsewhere, their space stays in use, and the result says that too. After a
crash, it only counts files that have no name left anywhere on the drive.

DiskPier also asks Windows for the free space. That can differ from what it counted, because other
programs use the drive meanwhile. If they differ by a lot, it says so.

Right before a clearing, DiskPier marks the last scan as out of date, until the new sizes are
saved. If saving fails, it tells you. What was cleared is gone either way, and after a restart
DiskPier scans again instead of showing old sizes.

**How DiskPier knows a file again:** by the number it has on the drive, its size, its dates, the time
of its last change, and where that change is in the journal that Windows keeps for the drive. A
program can set the dates, and with some effort the time of the last change, but not the journal. So
DiskPier notices another file with the same name, size and dates, and also an edit that restored the
dates. It doesn't read the files themselves for that. What a program wrote through memory only gets
into the journal when Windows writes it out, so DiskPier asks for that right before the
comparison. On a drive without a journal it clears nothing.

If a file has another name somewhere else, one name can go even if the file changed, because the other
one still shows all of it. The last name only goes if nothing changed.

## If it's interrupted

If the PC crashes or loses power halfway, DiskPier shows what was interrupted the next time you
open it. **Show** opens the place where the rest of the folder is.

| What had happened | What you can do |
| --- | --- |
| Nothing was deleted yet | Put the folder back, or finish |
| Nothing was deleted yet, but something in it was added or changed since | Put the folder back |
| Some files were deleted | Finish. This deletes only what is in the list |
| Some files were deleted, and the list is missing or damaged | Put back what is left |
| The note is lost | DiskPier leaves the folder alone and shows you where it is |

When DiskPier finishes, files and folders that were added, changed or replaced since then go back to
where the folder was, and it names them. If something with that name is there already, the new one
gets a number, as in `notes.txt (kept 1)`. Another crash changes nothing about that.

Notes and lists from an earlier build don't say enough about the files, so what they are about can only
be put back. The same goes for a list that didn't fit on a full drive.

## What DiskPier never does

- Clear anything by itself. Limits and the daily scan only tell you.
- Follow links and junctions out of a folder.
- Ask for administrator rights. If it has them anyway, or Windows won't say, it clears nothing and
  puts nothing back. With User Account Control turned off in Windows, every program of an
  administrator has these rights, so DiskPier can't clear anything there.
- Clean the registry, uninstall programs or look for duplicates.

## Limits of these checks

- The comparison starts with the preview. What you changed before it, more than ten minutes ago and
  with the old dates restored, looks like part of the package or build.
- Anything that touches a file counts as a change, even if its content is the same, such as another
  name for it or a virus scanner that leaves a mark. DiskPier then keeps the file.
- If a clearing stopped halfway, a file of which DiskPier had deleted one of several names can stay,
  although nobody changed it.
- Deleting one name of a file changes the file for Windows. DiskPier looks at it again right after that,
  to know its own change. An edit that is made, and gets the old dates back, entirely between these two
  steps would pass for DiskPier's. In a test that tried to hit that moment 148 times, none did.
- A history that is kept in another place, as some tools for dotfiles do, can't be seen from the
  folder, so DiskPier doesn't ask that one.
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

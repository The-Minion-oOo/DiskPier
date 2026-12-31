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
- There's another Git project inside.
- Part of it is kept in the cloud, or it's in a synced folder such as OneDrive.
- Windows won't let DiskPier see everything inside.
- It belongs to an installed program.

**Why?** next to each folder shows the reasons for its label.

## Your files inside a build folder

People and coding agents save notes and screenshots in `target` and
`node_modules`. DiskPier lists what the tool is known to put there. Everything
else is yours: it stays where it was, and the preview names it before you decide.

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
   it.
4. DiskPier writes a note to disk, then moves the folder into its own holding
   folder in one step. If anything has the folder open, Windows refuses and
   nothing happens.
5. It checks that it moved the folder you saw, and puts your own files back. The project
   folder can't be moved or swapped for a link meanwhile.
6. It deletes the rest. This doesn't use the Recycle Bin, because the space would
   stay in use.

If the PC crashes or loses power halfway, DiskPier shows what was interrupted the
next time you open it. You can put a folder back if deleting hadn't begun, and
finish it otherwise. If a note is lost, DiskPier leaves the folder alone and
shows you where it is.

## What DiskPier never does

- Clear anything by itself. Limits and the daily scan only tell you.
- Follow links and junctions out of a folder.
- Ask for administrator rights, or clear anything when you start it as administrator.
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
- Gradle stays in memory for hours after a build. DiskPier doesn't clear Gradle's
  downloads until it ends. `gradlew --stop` ends it at once.
  The Go caches wait for `go` and `gopls`, and NuGet's for `dotnet`, in the same way.
- Clearing a download cache means the next install needs the internet. A package
  that its author has removed can't be downloaded again.
- The deleting code is in [crates/diskpier-clean](../crates/diskpier-clean), and
  [Validation](VALIDATION.md) lists how I checked it and what I haven't tried.

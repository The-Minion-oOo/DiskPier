# Development

| Tool | Requirement |
| --- | --- |
| Windows | Windows 10 or 11 with the Edge WebView2 Runtime |
| Rust | Stable 1.98 or later with rustfmt and Clippy |
| C++ build tools | Visual Studio Build Tools with Desktop development with C++ |
| Tauri CLI | Version 2, for the installer |
| Node.js | Version 22 or later for the page tests, release and docs checks, and sample data |

See the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for
Windows setup. Install the CLI with `cargo install tauri-cli --version "^2" --locked`.
There's no npm project or frontend build.

## Checks

Run these from the repository root. CI runs the same ones, and also looks for
known vulnerabilities in the libraries with `cargo deny check advisories`.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
node --test tools/tests/ask.test.js tools/tests/update.test.js tools/tests/result.test.js tools/tests/release.test.mjs
node tools/check-release.mjs
node tools/check-docs.mjs
node tools/check-style.mjs
```

## Run and build

```powershell
cargo tauri dev
node tools/build-release.mjs
```

The second one runs `cargo tauri build` and keeps your folder names out of the program. It
writes `target\release\diskpier.exe` and an installer in `target\release\bundle\nsis`.
Neither is signed. Without an update key in `tauri.conf.json`, the program says that it can't
update itself and never asks GitHub. [Releasing](RELEASING.md) is about the key and about
making a release.

## Try it with made-up data

`sample-data.mjs` writes a scan of a PC that doesn't exist. DiskPier uses it when
`LOCALAPPDATA` points to that folder. Quit DiskPier from its icon by the clock first, or
the one that is already running opens instead.

```powershell
node tools/sample-data.mjs $env:TEMP\diskpier-sample
$env:LOCALAPPDATA = "$env:TEMP\diskpier-sample"
.\target\release\diskpier.exe
```

Don't choose **Scan again** in that window, because it scans your real drive.

## Try clearing without risk

Set `DISKPIER_PRACTICE` to `1`. DiskPier then refuses every folder that isn't below
one holding a file named `.diskpier-practice`, so you can make a few projects there
and clear those. Quit DiskPier from its icon by the clock first. The window says
**Practice mode** at the top when it is on, so check for that before you clear.

```powershell
$env:DISKPIER_PRACTICE = "1"
.\target\release\diskpier.exe
```

## Logo and pictures

The [logo page](LOGO.md) explains the design. After you change one of the SVG drawings
in `src-tauri/icons`, rebuild the PNG and ICO files next to them. This needs the Tauri
CLI.

```powershell
node tools/build-icons.mjs
```

`node tools/render-readme.mjs` draws the pictures in `docs/images` with Microsoft
Edge. They show the app's own page with the made-up scan. Add `logo`, `marketing` or
another name from the script to draw only those. `social-preview.png` goes under
**Settings > General > Social preview** in the GitHub repository.

## Measure the preview

`cargo bench -p diskpier-clean` makes projects with packages in a temporary folder and measures a
preview of one alone, with 300 unrelated projects beside it, and alone again. Only the
first two should be compared with each other.

## Command line tools

| Command | What it does |
| --- | --- |
| `cargo run --release --bin diskpier-scan -- C:\Code` | Scans a folder and prints its biggest folders |
| `cargo run --release --bin diskpier-report -- C:\` | Prints the labels and the reasons for them |
| `cargo run --release --bin diskpier-clear -- <folder>` | Shows what clearing would do. With `--yes` it clears, only in practice folders |

They're for development and aren't in the installer.

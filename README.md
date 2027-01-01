<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme-banner-dark.webp">
    <img src="docs/images/readme-banner-light.webp" alt="DiskPier. What just filled your drive? The first page with made-up data: weather-app grew by 44.8 GB this week, a chart of what was added each day, and the projects that grew the most." width="100%">
  </picture>
</p>

<h1 align="center">DiskPier</h1>

<p align="center">
  <b>See what filled your Windows drive, which project did it,<br>and clear only what can be rebuilt.</b>
</p>

<p align="center">
  <a href="https://github.com/The-Minion-oOo/DiskPier/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/The-Minion-oOo/DiskPier/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-27599a?style=flat-square&labelColor=1b2733">
  <img alt="Built with Rust and Tauri" src="https://img.shields.io/badge/Rust-Tauri-27599a?style=flat-square&labelColor=1b2733&logo=rust&logoColor=white">
  <img alt="No telemetry" src="https://img.shields.io/badge/telemetry-none-2a7d58?style=flat-square&labelColor=1b2733">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-27599a?style=flat-square&labelColor=1b2733"></a>
</p>

<p align="center">
  <a href="#see-what-grew">What grew</a> ·
  <a href="#clear-it-without-guessing">Clearing</a> ·
  <a href="#hear-about-it-in-time">Limits</a> ·
  <a href="#small-on-purpose">Size and speed</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="PRIVACY.md">Privacy</a>
</p>

You had 200 GB free last week. Now you have 40, and all you did was let a few coding
agents work.

That's how it goes. Each agent gets its own copy of the project, each copy gets its
own `target` or `node_modules`, and nobody cleans up afterwards. Windows calls it
"Other". DiskPier tells you it was three worktrees of one app.

> [!NOTE]
> **There's no download yet.** I'm still testing it. You can [build it yourself](#get-started)
> in a few minutes, or choose **Watch > Custom > Releases** to hear about the first one.

## See what grew

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme-grew-dark.webp">
  <img src="docs/images/readme-grew-light.webp" alt="The first page with made-up data. weather-app grew by 44.8 GB this week and C: is full in about 33 days at this pace. Below are a chart for 30 days, a table of projects, and a list of what is ready to clear." width="100%">
</picture>

<table>
  <tr>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/growth.svg" width="28" height="28" alt=""><br><b>Growth, not only size</b><br>Compare today with your last scan, last week or any number of days. Big and unchanged isn't the problem.</td>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/branch.svg" width="28" height="28" alt=""><br><b>Worktrees counted together</b><br>Agent worktrees from Claude Code, Codex and Cursor count for the project they belong to.</td>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/calendar.svg" width="28" height="28" alt=""><br><b>Days until it's full</b><br>This week's pace says how long the free space lasts.</td>
  </tr>
</table>

Want to look around yourself? Folders come as a list or as a map, coloured by what
can go.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme-map-dark.webp">
  <img src="docs/images/readme-map-light.webp" alt="The folder map with made-up data. Green is what can be rebuilt, orange is your call, and grey is kept." width="100%">
</picture>

## Clear it without guessing

Every folder gets one of three labels, and **Why?** shows the reasons.

| Label | Examples | DiskPier can clear it |
| --- | --- | --- |
| 🟢 **Rebuildable** | Rust `target`, `node_modules` with a lock file, `.next`, Gradle `build`, .NET `obj`, and the caches of npm, pip, uv, Cargo, Gradle, NuGet and Go | Yes |
| 🔶 **Your call** | Ollama, Hugging Face and LM Studio models, finished builds, temporary files | No, you decide |
| ⬜ **Keep** | Your files, agent chats, programs, and anything DiskPier doesn't know | Never |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme-clear-dark.webp">
  <img src="docs/images/readme-clear-light.webp" alt="Three steps with made-up data. Choose folders that can be rebuilt. Check the preview with every folder and the files that stay. Done: 85 GB cleared, and two things of yours stayed where they were." width="100%">
</picture>

<table>
  <tr>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/note.svg" width="28" height="28" alt=""><br><b>Your notes stay</b><br>Did an agent save a screenshot in <code>target</code>? It stays, and the preview names it.</td>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/shield.svg" width="28" height="28" alt=""><br><b>Checked twice</b><br>Each folder is checked again right before it goes. Anything in use is skipped.</td>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/undo.svg" width="28" height="28" alt=""><br><b>Safe if it crashes</b><br>After a crash or power cut, you can put the folder back or finish the job. Files added since then stay.</td>
  </tr>
</table>

Clearing deletes for good, because the Recycle Bin would keep the space in use.
[Safety](docs/SAFETY.md) has the exact rules and their limits.

## Hear about it in time

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme-limits-dark.webp">
  <img src="docs/images/readme-limits-light.webp" alt="The Limits page with made-up data. weather-app is 14.3 GB over its limit of 60 GB, and a Windows notification says so." width="100%">
</picture>

Set a limit for free space or for one project. With **Stay by the clock** on, DiskPier
tells you once when a limit is passed, even with the window closed. It's off until you
turn it on, and it never clears anything by itself.

## Ask in plain words

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme-ask-dark.webp">
  <img src="docs/images/readme-ask-light.webp" alt="The Ask page with made-up data. The question is What grew this week, and the answer lists five projects with sizes and labels." width="100%">
</picture>

Fixed rules answer from your last scan. There's no AI model behind it, so there's no key,
no cost and nothing to send.

## Small on purpose

<table>
  <tr>
    <td align="center" valign="top" width="215"><h3>19 s</h3>to scan 5 million files</td>
    <td align="center" valign="top" width="215"><h3>112 MB</h3>of memory with the window open</td>
    <td align="center" valign="top" width="215"><h3>5.1 MB</h3>of memory by the clock</td>
    <td align="center" valign="top" width="215"><h3>3.0 MB</h3>installer</td>
  </tr>
</table>

I measured this on my own PC, and yours will differ. [Performance](docs/PERFORMANCE.md) says
how I did it.

## Your files stay your business

<table>
  <tr>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/offline.svg" width="28" height="28" alt=""><br><b>No telemetry</b><br>DiskPier itself only goes online to look for updates, and you can turn that off.</td>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/user.svg" width="28" height="28" alt=""><br><b>No account</b><br>And no administrator rights either.</td>
    <td align="center" valign="top" width="33%"><img src="docs/images/icons/eye.svg" width="28" height="28" alt=""><br><b>Scans only read</b><br>Names, sizes and dates, plus a few project files such as <code>package.json</code>.</td>
  </tr>
</table>

[Privacy](PRIVACY.md) lists every file DiskPier keeps and how to remove it.

## Get started

You need Windows 10 or 11, [Rust](https://rustup.rs) and the
[Tauri tools for Windows](https://v2.tauri.app/start/prerequisites/).

```powershell
git clone https://github.com/The-Minion-oOo/DiskPier.git
cd DiskPier
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

Then run the installer in `target\release\bundle\nsis`. [Install](docs/INSTALL.md) has the
details, and how to remove it again.

## What it doesn't do

- Clean the registry, uninstall programs, find duplicates or "boost" anything.
- Clear anything by itself.
- Clear folders on a drive other than the one with its own data, normally `C:`. It can
  scan the others.
- Run on macOS or Linux.

Good to know: build folders of tools that DiskPier doesn't know are only **Your call** or
**Keep**. If a folder has the wrong label,
[tell me about it](https://github.com/The-Minion-oOo/DiskPier/issues/new?template=wrong_label.yml). That helps everyone who
uses the same tool.

## Documentation

| Using it | Understanding it | Working on it |
| --- | --- | --- |
| [Install](docs/INSTALL.md) | [Safety](docs/SAFETY.md) | [Development](docs/DEVELOPMENT.md) |
| [Privacy](PRIVACY.md) | [Architecture](docs/ARCHITECTURE.md) | [Contributing](CONTRIBUTING.md) |
| [Changelog](CHANGELOG.md) | [Performance](docs/PERFORMANCE.md) | [Roadmap](docs/ROADMAP.md) |
| [Report a vulnerability](SECURITY.md) | [Validation](docs/VALIDATION.md) | [Third-party notices](THIRD_PARTY_NOTICES.md) |
| | | [Logo and marketing pictures](docs/LOGO.md) |
| | | [Releasing](docs/RELEASING.md) |

Every picture shows the app's own pages with made-up projects. The notification is drawn.

<p align="center">
  If DiskPier gives you some gigabytes back, a star helps others find it.<br>
  Made with ❤️ by The_Minion_oOo
</p>

# Logo

A disk rises over a pier like a moon. The moon pulls the tide, and the tide fills
the harbor while nobody is looking. A drive fills the same way, and DiskPier is the
place to stand and see it coming.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/logo/parts-dark.webp">
    <img src="images/logo/parts-light.webp" alt="The DiskPier logo with its five parts labeled: the slice, the night, the disk, the pier and the water" width="720">
  </picture>
</p>

## What each part means

- **The disk** is the space in use. It's the largest shape, because a full drive is
  the reason to open the app. The hole in the middle makes it a disk and not only a moon.
- **The slice** is the space that is still free. It has its own color and stands a
  little apart, so you see it first.
- **The pier** is one fixed place to look. It holds the disk the way DiskPier holds
  the list of what grew.
- **The water** is the tide. It comes in slowly, and you notice it late.
- **The night** is when it happens. Coding agents build while you do something else.

The slice doesn't show how full your own drive is. The logo always looks the same.

## The same harbor as TextPier

[TextPier](https://github.com/The-Minion-oOo/TextPier) is my other app. Both logos have
the same night, pier and water. A message sits on one pier and a disk on the other, so
you can tell that they belong together and still tell them apart on the taskbar.

## Ideas I set aside

| | Idea | Why not |
| :---: | --- | --- |
| <img src="images/logo/previous.svg" alt="Three bars on a pier" width="64"> | **Previous logo.** Bars that grow on a pier. | A placeholder. It looked like any chart, and the dark teal disappeared against a dark title bar. |
| <img src="images/logo/cargo-day.svg" alt="Crates stacked on a pier" width="64"> | **Cargo day.** Every build leaves a crate on the dock. | Six small crates run together at 16 px. |
| <img src="images/logo/high-water.svg" alt="A tide gauge under a pier" width="64"> | **High water.** A tide gauge under the pier. | It shows no disk, and the gauge is hard to read when small. |
| <img src="images/logo/crane.svg" alt="A harbor crane lifting one crate" width="64"> | **The crane.** It lifts one crate and leaves the rest. | It's about clearing. DiskPier first shows you what grew. |
| <img src="images/logo/load-line.svg" alt="A half-filled ring with a line through it" width="64"> | **Load line.** The mark on a ship that says how much is safe. | It can remind you of the London Underground sign. |
| <img src="images/logo/lighthouse.svg" alt="A lighthouse shining on dark blocks" width="64"> | **Lighthouse.** It shows what is there and touches nothing. | Many logos have a lighthouse, and this one has no disk or pier. |

## Small sizes

Windows shows the logo at 16 to 32 px most of the time, so those sizes have their own
drawing. It drops the soft edges and lines up the pier and the cut in the disk with
whole pixels.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="images/logo/small-dark.webp">
    <img src="images/logo/small-light.webp" alt="Enlarged 16 pixel icons: the large drawing shrunk, the small drawing, and the sand and navy icons for the taskbar" width="720">
  </picture>
</p>

The icon by the clock has one color and leaves out the water. It's sand on a dark
taskbar and navy on a light one, and it changes when the taskbar does.

## Colors

| Part | Color |
| --- | --- |
| Disk | `#FFE3BD` to `#FFC27A` |
| Slice | `#8CC7F7` |
| Pier | `#FFC98A` |
| Night | `#34569C` to `#141D33` |
| Water | `#3F86C9` to `#24588F` |

## Marketing pictures

| Picture | Size | Good for |
| --- | --- | --- |
| [square.png](images/marketing/square.png) | 1080 × 1080 | A post on its own |
| [wide.png](images/marketing/wide.png) | 1600 × 900 | A post that shows the app, with made-up data |
| [header.png](images/marketing/header.png) | 1500 × 500 | The top of a profile |
| [name-light.png](images/marketing/name-light.png) | 640 × 200 | Logo and name on a light page, transparent |
| [name-dark.png](images/marketing/name-dark.png) | 640 × 200 | Logo and name on a dark page, transparent |
| [social-preview.png](images/social-preview.png) | 1280 × 640 | The link preview on GitHub |

<p align="center">
  <img src="images/marketing/header.png" alt="DiskPier. What just filled your drive? A disk over a pier at night." width="720">
</p>

### Lines to use

- **What just filled your drive?** The main line, and the one on the README.
- **Know when your drive is coming in full.** For the logo and its tide.
- **See what grew, and which project did it.** Next to a picture of the app.
- **Clear only what can be rebuilt.** When the question is whether it's safe.

### In one sentence

> DiskPier shows what filled your Windows drive, which project did it, and clears only
> what can be rebuilt.

### In a short post

> I had 200 GB free last week and 40 today. All I did was let a few coding agents work.
> DiskPier told me it was three worktrees of one app.
>
> It runs on Windows 10 and 11, never goes online and is open source.

There's no download yet, so a post shouldn't promise one. Link to the repository.

## Files

| File | Use |
| --- | --- |
| [icon.svg](../src-tauri/icons/icon.svg) | 48 px and larger |
| [icon-small.svg](../src-tauri/icons/icon-small.svg) | 16 to 32 px |
| [icon.png](../src-tauri/icons/icon.png) | 512 px picture with a transparent background |
| [tray-light.svg](../src-tauri/icons/tray-light.svg) | One color, for light backgrounds |
| [tray-dark.svg](../src-tauri/icons/tray-dark.svg) | One color, for dark backgrounds |

The logo and these pictures are under the [MIT License](../LICENSE), like the rest of the
repository. Use them when you write about DiskPier. Please don't use them as the logo of
another app. [Development](DEVELOPMENT.md#logo-and-pictures) explains how to rebuild them.

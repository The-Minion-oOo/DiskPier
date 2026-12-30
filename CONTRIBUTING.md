# Contributing

I keep changes small and reviewable. Each change has an issue with its scope
and checks, a branch from `main`, and a pull request that links the issue
with `Tracks #N`. CI must pass and I review the diff before I squash-merge
it and close the issue.

Use an [issue](https://github.com/The-Minion-oOo/DiskPier/issues/new/choose)
to discuss bugs and feature requests. Report vulnerabilities
[privately](SECURITY.md). Use made-up folder names in examples and
screenshots. `node tools/sample-data.mjs` writes a made-up scan for that.

Run the checks in [Development](docs/DEVELOPMENT.md) and describe the change
and what you verified. Follow the [Code of Conduct](CODE_OF_CONDUCT.md) when
taking part in the project.

## Labels

A wrong **Keep** costs somebody a little space. A wrong **Rebuildable** can cost
them their work. So a new rule for Rebuildable needs all of these:

- A marker that only the tool itself writes, or a project file beside the folder
  that says how it comes back. A folder name alone is never enough.
- A test with the real folder layout, and one with a look-alike that has to stay
  **Keep**.
- A sentence for **Why?** that says how the files come back.

## Changes to the clearing code

`crates/diskpier-clean` is the only code that deletes a person's files. Keep it
small, and add a test for each new way it can stop halfway. Read
[Safety](docs/SAFETY.md) first.

## Writing style

Docs, commit messages and PRs use plain language in the maintainer's own
voice: "I" for me, "you" for the reader. Name the file, setting or command
instead of describing it in general terms, and say plainly what the app
doesn't do. No filler phrases and no exclamation marks.
`node tools/check-style.mjs` flags the common filler words.

Use short actions or check names in issue and PR checklists.

# Releasing

There's no release yet. This page is how I make one. A release has four files:

| File | What it's for |
| --- | --- |
| `DiskPier_X.Y.Z_x64-setup.exe` | The installer |
| `DiskPier_X.Y.Z_x64-setup.exe.sig` | The update signature of the installer |
| `latest.json` | Tells installed copies which version is the newest |
| `SHA256SUMS.txt` | Checksums of the other three |

## Two kinds of signature

The **update signature** is for DiskPier itself. An installed copy has my public key in it. It
installs an update only if the signature was made with my private key, for that version. Without
a public key in `tauri.conf.json`, as now, a build never looks for updates.

**Authenticode** is what Windows looks at. It needs a certificate that I don't have, so DiskPier
isn't signed that way. SmartScreen can warn about an unknown publisher, and the update
signature doesn't change that.

## Make the update key

I do this once, before the first release. The key is for DiskPier only.

1. Open PowerShell and choose a folder outside the repository that no cloud service copies.
   `CI` must not be set, because the command then makes a key without a password and doesn't ask.

   ```powershell
   Remove-Item Env:CI -ErrorAction SilentlyContinue
   $key = "$env:USERPROFILE\DiskPier signing\diskpier.key"
   cargo tauri signer generate -w $key
   ```

2. Type a long password at `Password:` and again at `Password (one more time):`. Nothing shows
   while you type. Don't use `--password`, because PowerShell can save it in its history. The
   command also accepts an empty password, so don't just press Enter.

   It writes the private key to `diskpier.key` and the public key to `diskpier.key.pub`. If a file
   with that name is already there, it stops. Don't add `--force`, which would replace the old key.

3. Check that the key needs its password. The first command has to fail with `Wrong password`.
   The second one asks for the password and has to work.

   ```powershell
   Set-Content "$env:TEMP\signing-test.txt" "test"
   cargo tauri signer sign -f $key --password= "$env:TEMP\signing-test.txt"
   cargo tauri signer sign -f $key --app-version 0.0.0 "$env:TEMP\signing-test.txt"
   Remove-Item "$env:TEMP\signing-test.txt*"
   ```

4. Save a copy of `diskpier.key` on a USB stick or another drive that stays offline. Save the
   password in a password manager. Keep the two apart, so nobody finds both in one place. Then
   repeat the third step with the copy.

5. Put the text of `diskpier.key.pub` into `plugins.updater.pubkey` in
   `src-tauri/tauri.conf.json`. Only the public key goes into the repository. This check refuses
   a private key there, so run it before the commit:

   ```powershell
   node tools/check-release.mjs
   ```

## Give GitHub the key

1. Under **Settings > Environments**, make an environment named `release`. Under **Deployment
   branches and tags**, allow only the tag pattern `v*`. Add yourself under **Required
   reviewers**, so nothing is signed until you approve it.
2. Add two environment secrets there: `TAURI_SIGNING_PRIVATE_KEY` with the text of
   `diskpier.key`, and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` with the password.

   GitHub CLI can do the same after the environment exists. The first command reads the file, and
   the second one asks for the password.

   ```powershell
   cmd /c "gh secret set TAURI_SIGNING_PRIVATE_KEY --env release < ""$key"""
   gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --env release
   ```

Don't add them as repository secrets. Every workflow in the repository could read those.

## Make a release

1. Set the version in `src-tauri/Cargo.toml` and run `cargo check --workspace`, which updates
   `Cargo.lock`.
2. In the [changelog](../CHANGELOG.md), move the finished changes from `Next release` to a new
   heading like `## v1.2.3 — 2027-01-31`. Write the release notes in
   `docs/releases/v1.2.3.md`, with full `https://` links.
3. Run the checks in [Development](DEVELOPMENT.md) and the ones in
   [Validation](VALIDATION.md) that need a window. Merge the pull request and wait for CI on
   `main`.
4. Check the project once more and push the tag.

   ```powershell
   git switch main
   git pull --ff-only
   $tag = 'v1.2.3'
   node tools/check-release.mjs $tag
   if ($LASTEXITCODE -eq 0) {
     git tag -a $tag -m "DiskPier $tag"
     git push origin "refs/tags/$tag"
   }
   ```

5. Approve the `sign` job when the [release workflow](../.github/workflows/release.yml) asks. The
   workflow ends with a draft that only I can see.
6. Download the draft and check those files, not the ones on my PC.

   ```powershell
   $files = "$env:TEMP\diskpier-$tag"
   gh release download $tag --dir $files
   node tools/check-release.mjs $tag $files
   Get-ChildItem "$files\*.exe", "$files\latest.json" | ForEach-Object {
     gh attestation verify $_.FullName --repo The-Minion-oOo/DiskPier
   }
   ```

7. Install it on a Windows user or PC without DiskPier. From the second release on, also update an
   installed older version after publishing.
8. Publish the draft as the latest release. Installed copies find it from then on.

If something is wrong with a draft, delete the draft and the tag, fix it and start again. Don't
change the files of a published release. Make a new version instead.

## What the workflow does

| Job | What it does | What it can reach |
| --- | --- | --- |
| `build` | Checks that the tag is on `main`, runs the checks and builds the installer | Reads the repository |
| `sign` | Signs the installer for its version | The update key, but not the repository |
| `release` | Checks the signature, writes `latest.json` and the checksums, makes the draft | Writes releases |

The `build` job uses `Cargo.lock`, a fixed version of the Tauri CLI and no cache. It uses the
newest stable Rust, so two builds of the same tag can differ. The attestation says which commit
and workflow run the files came from.

[check-release.mjs](../tools/check-release.mjs) refuses a release if one of these is wrong:

- the version in `Cargo.toml`, the tag, the changelog, the file names or `latest.json`;
- the update key, the update address or another updater setting in `tauri.conf.json`;
- the signature, or the version that it was made for;
- the download address in `latest.json`, or a second platform in it;
- the size of the installer (below 64 MB) or of `latest.json` (below 64 kB), because DiskPier
  stops a bigger download before it keeps it;
- the checksums, or a missing or extra file.

It checks that the installer is an NSIS installer. It doesn't look at the program inside or
start it.

## If the key is lost or leaked

**Lost key or password:** installed copies accept no other key, so they can't update any more.
I'd have to make a new key and ask everybody to install the next version by hand.

**Leaked key:** whoever has the key and its password can sign an installer that DiskPier trusts.
They'd still need to get it onto the DiskPier releases page or change what a PC downloads. I
would delete both secrets, check the published files and make a new key. The next version has to be
signed with the old key and carry the new public key, and later ones are signed with the new key.
The release check refuses that one version in between, because its signature and its public key
don't match. Anybody who skips it has to install by hand.

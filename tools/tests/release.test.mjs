import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, truncateSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { MAX_INSTALLER_BYTES, MAX_MANIFEST_BYTES, checkPackage, checkProject, installerName, writePackage } from "../check-release.mjs";

const RELEASES = "https://github.com/The-Minion-oOo/DiskPier/releases";
const NAME = installerName("1.2.3");
const CHANGES = "- Open faster.\n- Show more folders in\n  the map.";

// A key that exists only while the test runs, in the format of `cargo tauri signer`.
function newKey() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const id = createHash("sha256").update(publicKey.export({ format: "der", type: "spki" })).digest().subarray(0, 8);
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32);
  const pack = (...lines) => Buffer.from(`${lines.join("\n")}\n`).toString("base64");
  return {
    publicKey: pack("untrusted comment: minisign public key", Buffer.concat([Buffer.from("Ed"), id, raw]).toString("base64")),
    sign(bytes, version) {
      const comment = `timestamp:1\tfile:${NAME}${version ? `\tversion:${version}` : ""}`;
      const main = sign(null, createHash("blake2b512").update(bytes).digest(), privateKey);
      const global = sign(null, Buffer.concat([main, Buffer.from(comment)]), privateKey);
      const first = Buffer.concat([Buffer.from("ED"), id, main]).toString("base64");
      return pack("untrusted comment: signature", first, `trusted comment: ${comment}`, global.toString("base64"));
    },
  };
}

// The few bytes that tell an NSIS installer from another program.
function newInstaller(machine = 0x14c) {
  const bytes = Buffer.alloc(512);
  bytes.write("MZ");
  bytes.writeUInt32LE(0x80, 0x3c);
  bytes.write("PE\0\0", 0x80, "latin1");
  bytes.writeUInt16LE(machine, 0x84);
  bytes.write("NullsoftInst", 0x100);
  return bytes;
}

const key = newKey();
const release = { version: "1.2.3", publicKey: key.publicKey, changes: CHANGES };

function signedFolder(t, { installer = newInstaller(), signature = key.sign(installer, "1.2.3") } = {}) {
  const folder = mkdtempSync(join(tmpdir(), "diskpier-release-"));
  t.after(() => rmSync(folder, { recursive: true }));
  writeFileSync(join(folder, NAME), installer);
  writeFileSync(join(folder, `${NAME}.sig`), signature);
  return folder;
}

function finishedFolder(t) {
  const folder = signedFolder(t);
  writePackage(folder, release);
  return folder;
}

// Changes latest.json and the checksum with it, as somebody who can edit the release could.
function changeManifest(folder, change) {
  const path = join(folder, "latest.json");
  const before = readFileSync(path);
  const manifest = JSON.parse(before);
  const after = change(manifest) ?? JSON.stringify(manifest);
  writeFileSync(path, after);
  const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
  const sums = join(folder, "SHA256SUMS.txt");
  writeFileSync(sums, readFileSync(sums, "utf8").replace(hash(before), hash(after)));
}

const updater = (changes = {}) => ({
  pubkey: key.publicKey,
  endpoints: [`${RELEASES}/latest/download/latest.json`],
  requireSignedVersion: true,
  windows: { installMode: "passive" },
  ...changes,
});

const project = ({ config = updater(), ...changes } = {}) => checkProject({
  cargo: '[package]\nname = "diskpier"\nversion = "1.2.3"\n\n[dependencies]\nserde = { version = "1" }\n',
  config: { plugins: { updater: config } },
  changelog: `# Changelog\n\n## Next release\n\n## v1.2.3 — 2027-01-02\n\n${CHANGES}\n\n## v1.2.2 — 2027-01-01\n\n- Older.\n`,
  readNotes: (path) => (path === "docs/releases/v1.2.3.md" ? "Read [Install](https://example.com)." : undefined),
  tag: "v1.2.3",
  ...changes,
});

test("valid signed package passes", (t) => {
  const folder = finishedFolder(t);
  checkPackage(folder, release);
  const manifest = JSON.parse(readFileSync(join(folder, "latest.json"), "utf8"));
  assert.deepEqual(Object.keys(manifest.platforms), ["windows-x86_64"]);
  assert.equal(manifest.platforms["windows-x86_64"].url, `${RELEASES}/download/v1.2.3/DiskPier_1.2.3_x64-setup.exe`);
  assert.equal(manifest.notes, CHANGES);
});

test("modified package is refused", (t) => {
  const installer = newInstaller();
  const signature = key.sign(installer, "1.2.3");
  installer[300] ^= 1;
  assert.throws(() => writePackage(signedFolder(t, { installer, signature }), release), /doesn't match the installer/);

  const folder = finishedFolder(t);
  writeFileSync(join(folder, NAME), installer);
  assert.throws(() => checkPackage(folder, release), /doesn't match the installer/);
});

test("package signed by an unrelated key is refused", (t) => {
  const signature = newKey().sign(newInstaller(), "1.2.3");
  assert.throws(() => writePackage(signedFolder(t, { signature }), release), /made with another key/);

  // The same key number on it doesn't help.
  const lines = Buffer.from(signature, "base64").toString().split("\n");
  const first = Buffer.from(lines[1], "base64");
  Buffer.from(Buffer.from(key.publicKey, "base64").toString().split("\n")[1], "base64").copy(first, 2, 2, 10);
  lines[1] = first.toString("base64");
  const renamed = Buffer.from(lines.join("\n")).toString("base64");
  assert.throws(() => writePackage(signedFolder(t, { signature: renamed }), release), /doesn't match the installer/);
});

test("wrong signed version is refused", (t) => {
  for (const version of ["1.2.2", "1.2.30", undefined]) {
    const signature = key.sign(newInstaller(), version);
    assert.throws(() => writePackage(signedFolder(t, { signature }), release), /not for version 1\.2\.3/);
  }
  const old = Buffer.from(key.sign(newInstaller(), "1.2.2"), "base64").toString();
  const signature = Buffer.from(old.replace("version:1.2.2", "version:1.2.3")).toString("base64");
  assert.throws(() => writePackage(signedFolder(t, { signature }), release), /changed comment/);
});

test("unexpected source URL is refused", (t) => {
  for (const url of [
    `https://example.com/${NAME}`,
    `http://github.com/The-Minion-oOo/DiskPier/releases/download/v1.2.3/${NAME}`,
    `${RELEASES}/download/v1.2.2/${NAME}`,
  ]) {
    const folder = finishedFolder(t);
    changeManifest(folder, (m) => { m.platforms["windows-x86_64"].url = url; });
    assert.throws(() => checkPackage(folder, release), /The address in latest\.json must be/);
  }
});

test("older version or another tag is refused", (t) => {
  assert.equal(project().version, "1.2.3");
  for (const tag of ["v1.2.2", "v1.2.4", "1.2.3", "v1.2.3-beta", ""]) {
    assert.throws(() => project({ tag }), /The tag must be v1\.2\.3/);
  }
  assert.throws(() => project({ cargo: '[package]\nversion = "1.2.2"\n', tag: "v1.2.2" }), /newest dated heading/);
  assert.throws(() => project({ config: updater(), cargo: '[package]\n[dependencies]\nversion = "1.2.3"\n' }), /Set a version/);

  const folder = finishedFolder(t);
  changeManifest(folder, (m) => { m.version = "1.2.2"; });
  assert.throws(() => checkPackage(folder, release), /must announce version 1\.2\.3/);
});

test("missing manifest is refused", (t) => {
  const folder = finishedFolder(t);
  rmSync(join(folder, "latest.json"));
  assert.throws(() => checkPackage(folder, release), /Missing from the release: latest\.json/);
});

test("malformed manifest is refused", (t) => {
  const cases = [
    [() => "{", /not valid JSON/],
    [() => "null", /must have exactly/],
    [(m) => { delete m.platforms; }, /must have exactly/],
    [(m) => { m.pub_date = "yesterday"; }, /no valid date/],
    [(m) => { m.notes = "Other"; }, /CHANGELOG\.md/],
    [(m) => { m.platforms["windows-x86_64-nsis"] = m.platforms["windows-x86_64"]; }, /must have exactly windows-x86_64/],
    [(m) => { m.platforms["windows-x86_64"].signature += "\n"; }, /differs from the \.sig file/],
    [(m) => { m.notes = "x".repeat(MAX_MANIFEST_BYTES); }, /must be smaller than 64000 bytes/],
  ];
  for (const [change, message] of cases) {
    const folder = finishedFolder(t);
    changeManifest(folder, change);
    assert.throws(() => checkPackage(folder, release), message);
  }
});

test("missing signature is refused", (t) => {
  const folder = finishedFolder(t);
  rmSync(join(folder, `${NAME}.sig`));
  assert.throws(() => checkPackage(folder, release), /Missing from the release: .*\.sig/);
  assert.throws(() => writePackage(signedFolder(t, { signature: "" }), release), /not valid base64/);
  // The updater can't read a signature with a line break after it.
  const signature = `${key.sign(newInstaller(), "1.2.3")}\n`;
  assert.throws(() => writePackage(signedFolder(t, { signature }), release), /not valid base64/);
});

test("oversized installer is refused", (t) => {
  const folder = signedFolder(t);
  truncateSync(join(folder, NAME), MAX_INSTALLER_BYTES);
  assert.throws(() => writePackage(folder, release), /must be smaller than 64000000 bytes/);
});

test("other programs, extra files and wrong checksums are refused", (t) => {
  const writes = (installer) => () => writePackage(signedFolder(t, { installer }), release);
  assert.throws(writes(Buffer.from("<html>Not found</html>")), /not a Windows program/);
  assert.throws(writes(newInstaller(0x8664)), /not an NSIS installer/);

  const extra = finishedFolder(t);
  writeFileSync(join(extra, "diskpier.exe"), "");
  assert.throws(() => checkPackage(extra, release), /Not part of the release: diskpier\.exe/);

  const sums = finishedFolder(t);
  writeFileSync(join(sums, "SHA256SUMS.txt"), `${"0".repeat(64)}  ${NAME}\n`);
  assert.throws(() => checkPackage(sums, release), /SHA256SUMS\.txt doesn't match/);
});

test("release without a dated heading or notes is refused", () => {
  assert.throws(() => project({ changelog: "## Next release\n\n- Something.\n" }), /newest dated heading/);
  assert.throws(() => project({ changelog: "## v1.2.3 — 2027-01-02\n\n## v1.2.2 — 2027-01-01\n\n- Old.\n" }), /List the changes/);
  assert.throws(() => project({ readNotes: () => undefined }), /Write the release notes/);
  assert.throws(() => project({ readNotes: () => "[Install](../INSTALL.md)" }), /must start with https/);
});

test("update_signing_configuration_is_validated", () => {
  const refused = (changes, message) => assert.throws(() => project({ config: updater(changes) }), message);
  refused({ pubkey: "" }, /There is no update key/);
  refused({ pubkey: undefined }, /not valid base64/);
  refused({ pubkey: "not a key" }, /not valid base64/);
  refused({ pubkey: `${key.publicKey}\n` }, /not valid base64/);
  const secret = `untrusted comment: rsign encrypted secret key\n${Buffer.alloc(158, 1).toString("base64")}\n`;
  refused({ pubkey: Buffer.from(secret).toString("base64") }, /not a public key/);
  refused({ requireSignedVersion: false }, /requireSignedVersion/);
  refused({ endpoints: [] }, /only update address/);
  refused({ endpoints: [`${RELEASES}/latest/download/latest.json`, "https://example.com/latest.json"] }, /only update address/);
  refused({ endpoints: ["http://github.com/The-Minion-oOo/DiskPier/releases/latest/download/latest.json"] }, /only update address/);
  refused({ allowDowngrades: true }, /must have exactly/);
  refused({ dangerousAcceptInvalidCerts: true }, /must have exactly/);
});

test("development build without an update key is still allowed", () => {
  const config = updater({ pubkey: "" });
  const result = project({ config, tag: undefined, changelog: "", readNotes: () => undefined });
  assert.deepEqual(result, { version: "1.2.3", publicKey: "" });
  // The rest of the settings count there too.
  assert.throws(() => project({ config: { ...config, requireSignedVersion: false }, tag: undefined }), /requireSignedVersion/);
});

test("only the sign job gets the update key", () => {
  const path = new URL("../../.github/workflows/release.yml", import.meta.url);
  const workflow = readFileSync(path, "utf8").replaceAll("\r\n", "\n");
  const jobs = workflow.split("\njobs:\n")[1].split(/\n(?=  [a-z]+:\n)/);
  assert.deepEqual(jobs.map((job) => job.trim().split(":")[0]), ["build", "sign", "release"]);
  for (const name of ["TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD"]) {
    assert.deepEqual(jobs.map((job) => job.includes(`secrets.${name} }}`)), [false, true, false]);
  }
  assert.match(jobs[1], /^    permissions: \{\}$/m);
  for (const [, version] of workflow.matchAll(/uses: [^@\s]+@(\S+)/g)) assert.match(version, /^[a-f0-9]{40}$/);
});

// Checks a release before anybody can download it.
// Usage:
//   node tools/check-release.mjs                        the project, also without an update key
//   node tools/check-release.mjs v1.2.3                 the project is ready for this tag
//   node tools/check-release.mjs v1.2.3 <folder>        the finished release files too
//   node tools/check-release.mjs v1.2.3 <folder> --write
//                       writes latest.json and SHA256SUMS.txt next to a signed installer first
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// The app stops a download at these sizes, so a bigger file could never be installed.
export const MAX_INSTALLER_BYTES = 64_000_000;
export const MAX_MANIFEST_BYTES = 64_000;

const RELEASES = "https://github.com/The-Minion-oOo/DiskPier/releases";
const ENDPOINT = `${RELEASES}/latest/download/latest.json`;
const PLATFORM = "windows-x86_64";
const MANIFEST = "latest.json";
const SUMS = "SHA256SUMS.txt";
const VERSION = /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/;
const root = fileURLToPath(new URL("..", import.meta.url));

export const installerName = (version) => `DiskPier_${version}_x64-setup.exe`;

function need(ok, message) {
  if (!ok) throw new Error(message);
}

function needOnly(object, keys, what) {
  const found = object && typeof object === "object" ? Object.keys(object).sort().join(", ") : "nothing";
  need(found === [...keys].sort().join(", "), `${what} must have exactly ${keys.join(", ")}. It has ${found}.`);
}

// The updater refuses base64 with a line break or a space in it, and Node doesn't.
function fromBase64(text, what) {
  const bytes = Buffer.from(text ?? "", "base64");
  need(bytes.length && bytes.toString("base64") === text, `${what} is not valid base64.`);
  return bytes;
}

const linesOf = (text, what) => fromBase64(text, what).toString("utf8").split(/\r?\n/);

function readPublicKey(text) {
  const what = "The update key in tauri.conf.json";
  const bytes = fromBase64(linesOf(text, what)[1], what);
  need(bytes.length === 42 && bytes.toString("latin1", 0, 2) === "Ed", `${what} is not a public key.`);
  const der = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), bytes.subarray(10)]);
  return { id: bytes.subarray(2, 10), key: createPublicKey({ key: der, format: "der", type: "spki" }) };
}

// The same checks as in tauri-plugin-updater: the key, the file, the signed comment and the
// version in that comment.
export function checkSignature(installer, signature, publicKey, version) {
  const what = "The installer's signature";
  const { id, key } = readPublicKey(publicKey);
  const [, main, comment, global] = linesOf(signature, what);
  const signed = fromBase64(main, what);
  need(signed.length === 74 && signed.toString("latin1", 0, 2) === "ED", `${what} has an unknown format.`);
  need(comment?.startsWith("trusted comment: "), `${what} has no signed comment.`);
  need(signed.subarray(2, 10).equals(id), `${what} was made with another key.`);
  const digest = createHash("blake2b512").update(installer).digest();
  need(verify(null, digest, key, signed.subarray(10)), `${what} doesn't match the installer.`);
  const trusted = comment.slice("trusted comment: ".length);
  const bound = Buffer.concat([signed.subarray(10), Buffer.from(trusted)]);
  need(verify(null, bound, key, fromBase64(global, what)), `${what} has a changed comment.`);
  const versions = trusted.split("\t").filter((field) => field.startsWith("version:"));
  need(versions.length === 1 && versions[0] === `version:${version}`, `${what} is not for version ${version}.`);
}

// The start of every NSIS installer is a 32-bit program, also when it installs a 64-bit one.
// So this catches a wrong file, but says nothing about the program inside.
function checkInstaller(bytes) {
  const at = bytes.length > 64 ? bytes.readUInt32LE(0x3c) : 0;
  const isProgram = bytes.toString("latin1", 0, 2) === "MZ" && at + 6 <= bytes.length &&
    bytes.toString("latin1", at, at + 4) === "PE\0\0";
  need(isProgram, "The installer is not a Windows program.");
  need(bytes.readUInt16LE(at + 4) === 0x14c && bytes.includes("NullsoftInst"), "The program is not an NSIS installer.");
}

function cargoVersion(cargo) {
  const section = cargo.split(/^\[package\]\s*$/m)[1]?.split(/^\[/m)[0] ?? "";
  const version = section.match(/^version\s*=\s*"([^"]*)"/m)?.[1];
  need(VERSION.test(version), "Set a version like 1.2.3 in src-tauri/Cargo.toml.");
  return version;
}

function changesIn(changelog, tag) {
  const heading = changelog.match(/^## (v\S+) — \d{4}-\d{2}-\d{2}$/m);
  need(heading?.[1] === tag, `The newest dated heading in CHANGELOG.md must be for ${tag}.`);
  const changes = changelog.slice(heading.index + heading[0].length).split(/^## /m)[0].trim();
  need(/^- \S/m.test(changes), `List the changes under ${tag} in CHANGELOG.md.`);
  return changes;
}

// Without a tag this is the check for everyday work, where the update key may still be missing.
export function checkProject({ cargo, config, changelog, readNotes, tag }) {
  const version = cargoVersion(cargo);
  need((config.version ?? version) === version, "tauri.conf.json and Cargo.toml must have the same version.");

  const updater = config.plugins?.updater;
  // Other options can allow downgrades or plain connections, so a new one has to be added here.
  needOnly(updater, ["pubkey", "endpoints", "requireSignedVersion", "windows"], "The updater in tauri.conf.json");
  need(updater.requireSignedVersion === true, "Set requireSignedVersion to true in tauri.conf.json.");
  const only = Array.isArray(updater.endpoints) && updater.endpoints.length === 1 && updater.endpoints[0];
  need(only === ENDPOINT, `The only update address in tauri.conf.json must be ${ENDPOINT}.`);
  const publicKey = updater.pubkey;
  if (publicKey !== "") readPublicKey(publicKey);
  if (tag === undefined) return { version, publicKey };

  need(tag === `v${version}`, `The tag must be v${version}, the version in src-tauri/Cargo.toml.`);
  need(publicKey, "There is no update key in tauri.conf.json, so nobody could install the next update.");
  const changes = changesIn(changelog, tag);
  const notes = readNotes(`docs/releases/${tag}.md`);
  need(notes?.trim(), `Write the release notes in docs/releases/${tag}.md.`);
  need(!/\]\((?!https:\/\/)/.test(notes), `Links in docs/releases/${tag}.md must start with https://.`);
  return { version, publicKey, changes };
}

function checkManifest(text, { version, changes }, signature) {
  let manifest;
  try {
    manifest = JSON.parse(text);
  } catch {
    throw new Error(`${MANIFEST} is not valid JSON.`);
  }
  needOnly(manifest, ["version", "notes", "pub_date", "platforms"], MANIFEST);
  need(manifest.version === version, `${MANIFEST} must announce version ${version}.`);
  need(manifest.notes === changes, `The notes in ${MANIFEST} must be the ones in CHANGELOG.md.`);
  need(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(manifest.pub_date), `${MANIFEST} has no valid date.`);
  // The updater prefers an entry named windows-x86_64-nsis, so a second one could replace this.
  needOnly(manifest.platforms, [PLATFORM], `platforms in ${MANIFEST}`);
  const entry = manifest.platforms[PLATFORM];
  needOnly(entry, ["url", "signature"], `${PLATFORM} in ${MANIFEST}`);
  const url = `${RELEASES}/download/v${version}/${installerName(version)}`;
  need(entry.url === url, `The address in ${MANIFEST} must be ${url}.`);
  need(entry.signature === signature, `The signature in ${MANIFEST} differs from the .sig file.`);
}

function checkFiles(folder, expected) {
  const found = readdirSync(folder);
  const missing = expected.filter((name) => !found.includes(name));
  const extra = found.filter((name) => !expected.includes(name));
  need(!missing.length, `Missing from the release: ${missing.join(", ")}.`);
  need(!extra.length, `Not part of the release: ${extra.join(", ")}.`);
}

// The signature, if the installer is the signed one for this version.
function checkSigned(folder, { version, publicKey }) {
  const path = join(folder, installerName(version));
  need(statSync(path).size < MAX_INSTALLER_BYTES, `The installer must be smaller than ${MAX_INSTALLER_BYTES} bytes.`);
  const installer = readFileSync(path);
  checkInstaller(installer);
  const signature = readFileSync(`${path}.sig`, "utf8");
  checkSignature(installer, signature, publicKey, version);
  return signature;
}

function sums(folder, version) {
  const names = [installerName(version), `${installerName(version)}.sig`, MANIFEST];
  const hash = (name) => createHash("sha256").update(readFileSync(join(folder, name))).digest("hex");
  return names.map((name) => `${hash(name)}  ${name}\n`).join("");
}

export function checkPackage(folder, release) {
  const name = installerName(release.version);
  checkFiles(folder, [name, `${name}.sig`, MANIFEST, SUMS]);
  const signature = checkSigned(folder, release);
  const manifest = join(folder, MANIFEST);
  need(statSync(manifest).size < MAX_MANIFEST_BYTES, `${MANIFEST} must be smaller than ${MAX_MANIFEST_BYTES} bytes.`);
  checkManifest(readFileSync(manifest, "utf8"), release, signature);
  need(readFileSync(join(folder, SUMS), "utf8") === sums(folder, release.version), `${SUMS} doesn't match the files.`);
}

export function writePackage(folder, release, date = new Date()) {
  const { version, changes } = release;
  const name = installerName(version);
  checkFiles(folder, [name, `${name}.sig`]);
  const signature = checkSigned(folder, release);
  const url = `${RELEASES}/download/v${version}/${name}`;
  const platforms = { [PLATFORM]: { url, signature } };
  const manifest = { version, notes: changes, pub_date: date.toISOString(), platforms };
  writeFileSync(join(folder, MANIFEST), `${JSON.stringify(manifest, null, 2)}\n`);
  writeFileSync(join(folder, SUMS), sums(folder, version));
  checkPackage(folder, release);
}

// Git may check files out with Windows line ends, and the notes must not depend on that.
const read = (path) => readFileSync(join(root, path), "utf8").replaceAll("\r\n", "\n");

function readNotes(path) {
  try {
    return read(path);
  } catch {
    return undefined;
  }
}

function main(args) {
  const write = args.includes("--write");
  const [tag, folder, ...rest] = args.filter((arg) => arg !== "--write");
  need(!rest.length && !tag?.startsWith("-"), "Usage: node tools/check-release.mjs [tag [folder [--write]]]");
  need(folder || !write, "Name the folder with the signed installer.");
  const release = checkProject({
    cargo: read("src-tauri/Cargo.toml"),
    config: JSON.parse(read("src-tauri/tauri.conf.json")),
    changelog: read("CHANGELOG.md"),
    readNotes,
    tag,
  });
  if (folder) (write ? writePackage : checkPackage)(resolve(folder), release);
  if (folder) return `The release files for ${tag} pass.`;
  if (tag) return `The project is ready for ${tag}. This didn't check any release files.`;
  return release.publicKey
    ? `The update settings pass for ${release.version}. This is not a release check.`
    : `The update settings pass for ${release.version}, but there is no update key yet. A release would be refused.`;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    console.log(main(process.argv.slice(2)));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}

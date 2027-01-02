// Builds the app and its installer without your folder names in them. Rust otherwise
// writes the path of every source file into the program.
// Usage: node tools/build-release.mjs [options for cargo tauri build]
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url)).replace(/\\$/, "");
// The last one that fits counts, so the narrow ones come last.
const names = [
  [homedir(), "~"],
  [process.env.CARGO_HOME ?? join(homedir(), ".cargo"), "cargo"],
  [root, "diskpier"],
];
const flags = names.map(([path, name]) => `--remap-path-prefix=${path}=${name}`);
const env = { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f") };
// The installer is signed for updates later, on its own. The key has no place in a build that
// runs the code of every library.
for (const name of Object.keys(env)) if (/^TAURI_SIGNING_/i.test(name)) delete env[name];
const built = spawnSync("cargo", ["tauri", "build", ...process.argv.slice(2)], { cwd: root, env, stdio: "inherit" });
if (built.status !== 0) process.exit(built.status ?? 1);

const program = readFileSync(join(root, "target", "release", "diskpier.exe"));
const said = [program.toString("latin1"), program.toString("utf16le")].map((t) => t.toLowerCase().replaceAll("/", "\\"));
const left = names.filter(([path]) => said.some((t) => t.includes(path.toLowerCase())));
if (left.length) {
  console.error(`The program still names: ${left.map(([path]) => path).join(", ")}`);
  process.exit(1);
}
console.log("No folder names of this PC are in the program.");

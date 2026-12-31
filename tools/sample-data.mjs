// Writes a made-up scan, for the pictures in the docs and for trying the window.
// Usage: node tools/sample-data.mjs <folder>, then start DiskPier with LOCALAPPDATA
// set to that folder. Nothing in it comes from a real PC.
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const GB = 2 ** 30, DAY = 86400, HOME = "C:\\Users\\sam\\", CODE = HOME + "Code\\";
let seed = 7;
const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;

// Path, GB, verdict, project, what it is, how much of it is from the last days, extra.
const RUST = "Rust build files", NODE = "Website packages", WEB = "Website build cache", DONE = "Finished builds", CHATS = "Agent chat history", APPS = "Windows and programs", OWN = "Documents and photos";
const LEAVES = [
  [CODE + "weather-app\\target", 38.4, 0, "weather-app", RUST, { today: 4.1, week: 17.6, month: 11 }],
  [HOME + ".codex\\worktrees\\3f2a\\weather-app\\target", 21.7, 0, "weather-app", RUST, { today: 0, week: 12.9, month: 8.8 }, { agent: "Codex" }],
  [CODE + "weather-app\\.claude\\worktrees\\map-view\\target", 14.2, 0, "weather-app", RUST, { today: 2.6, week: 14.2, month: 0 }, { agent: "Claude Code", warnings: ["3 uncommitted files nearby"] }],
  [CODE + "weather-app\\src", 1.3, 2, "weather-app", null, { today: 0.01, week: 0.1, month: 0.3 }],
  [CODE + "photo-tools\\target", 24.9, 0, "photo-tools", RUST, { today: 0, week: 5.2, month: 13.5 }, { kept: [["screenshots", 0.02], ["notes.txt", 0.0001]] }],
  [CODE + "photo-tools\\samples", 6.8, 2, "photo-tools", null, { today: 0, week: 0.4, month: 1.1 }],
  [CODE + "recipe-site\\node_modules", 3.4, 0, "recipe-site", NODE, { today: 0.3, week: 1.9, month: 0.9 }],
  [CODE + "recipe-site\\.next", 5.6, 0, "recipe-site", WEB, { today: 0.9, week: 4.1, month: 1.5 }],
  [CODE + "recipe-site\\dist", 1.2, 1, "recipe-site", DONE, { today: 0, week: 0.6, month: 0.3 }],
  [CODE + "recipe-site\\public", 0.9, 2, "recipe-site", null, { today: 0, week: 0, month: 0.2 }],
  [CODE + "trail-map\\node_modules", 4.8, 0, "trail-map", NODE, { today: 0, week: 2.4, month: 1.6 }],
  [CODE + "trail-map\\src", 0.6, 2, "trail-map", null, { today: 0, week: 0, month: 0.1 }],
  [CODE + "chess-engine\\target", 11.6, 0, "chess-engine", RUST, { today: 0, week: 0, month: 2.1 }],
  [HOME + ".cargo\\registry", 7.9, 0, "Rust download cache", "Rust download cache", { today: 0.2, week: 1.4, month: 2 }],
  [HOME + "AppData\\Local\\npm-cache", 6.2, 0, "npm download cache", "npm download cache", { today: 0.1, week: 1.1, month: 1.8 }],
  [HOME + "AppData\\Local\\pip\\cache", 3.7, 0, "pip download cache", "pip download cache", { today: 0, week: 0.8, month: 0.6 }],
  [HOME + ".ollama\\models", 42.5, 1, "Ollama models", "Ollama models", { today: 0, week: 8.1, month: 9.4 }],
  [HOME + ".codex\\sessions", 3.1, 2, CHATS, CHATS, { today: 0.1, week: 0.9, month: 1.4 }],
  [HOME + ".claude\\projects", 2.4, 2, CHATS, CHATS, { today: 0.1, week: 0.7, month: 1.1 }],
  [HOME + "AppData\\Local\\Temp", 7.3, 1, "Temporary files", "Temporary files", { today: 0.3, week: 1.6, month: 1.9 }],
  [HOME + "Pictures", 61.8, 2, OWN, OWN, { today: 0, week: 0.6, month: 5.2 }],
  [HOME + "Videos", 88.4, 2, OWN, OWN, { today: 0, week: 2.2, month: 7.6 }],
  [HOME + "Documents", 12.7, 2, OWN, OWN, { today: 0.05, week: 0.3, month: 0.9 }],
  ["C:\\Program Files", 94.6, 2, APPS, APPS, { today: 0, week: 0.8, month: 6.1 }],
  ["C:\\Program Files (x86)", 31.2, 2, APPS, APPS, { today: 0, week: 0.2, month: 1.3 }],
  ["C:\\Windows", 38.9, 2, APPS, APPS, { today: 0.1, week: 1.2, month: 4.4 }],
  ["C:\\ProgramData", 14.1, 2, APPS, APPS, { today: 0, week: 0.3, month: 1.2 }],
];
// The same words as in crates/diskpier-core/src/label.rs.
const WHY = {
  [RUST]: "Rust makes these files again the next time you build. That includes any program you built here.",
  [NODE]: "Installing again brings back the same versions. The lock file lists them.",
  [WEB]: "The website tool makes these again when you build or start it.",
  [DONE]: "Building makes these again, but older versions and installers in here would be gone.",
  [CHATS]: "Your saved chats. Deleting them loses the history.",
  [APPS]: "Windows and your programs need these.",
  [OWN]: "Your own files.",
  "Ollama models": "You can download these again, but it takes a while. DiskPier can't tell which ones you still use.",
  "Temporary files": "Mostly leftovers, but programs that are open may still need some of them.",
  "Rust download cache": "Cargo downloads these again the next time you build.",
  "npm download cache": "npm downloads these again when a project needs them.",
  "pip download cache": "pip downloads these again when a project needs them.",
};

const share = (list, total) => { const all = list.reduce((a, b) => a + b, 0); return list.map((x) => Math.round((x / all) * total * GB)); };
const daysOf = ({ today, week, month }, size) => {
  const wave = (n, from) => Array.from({ length: n }, (_, i) => 0.15 + random() ** 2 * ((from + i) % 7 === 3 ? 0.2 : 1.6));
  const older = Math.min(Math.max(0, size - week - month) * 0.8, 24);
  return [Math.round(today * GB), ...share(wave(6, 1), week - today), ...share(wave(23, 7), month), ...share(wave(152, 30).map((x, i) => x * Math.exp(-i / 60)), older)];
};
/** Everything the window reads: the scan, the clearing history and the settings. */
export const sample = (at) => {
  seed = 7;
  const causes = [], items = [], added = [0, 0, 0], tree = [{ name: "C:\\", parent: 0, size: 0, week: 0, by: [0, 0, 0] }], known = new Map([["C:", 0]]);
  for (const [path, gb, verdict, name, what, recent, more = {}] of LEAVES) {
    const size = Math.round(gb * GB), days = daysOf(recent, gb), week = days.slice(0, 7).reduce((a, b) => a + b, 0);
    let cause = causes.find((c) => c.name === name);
    if (!cause) causes.push(cause = { id: causes.length, name, size: 0, by: [0, 0, 0], grown: [0, 0, 0], own: 0, days: Array(182).fill(0) });
    cause.size += size;
    cause.by[verdict] += size;
    days.forEach((b, i) => (cause.days[i] += b));
    [days[0], days[0] + days[1], week].forEach((b, i) => (cause.grown[i] += b));
    cause.own += days.slice(0, 30).reduce((a, b) => a + b, 0);
    added[verdict] += week;
    let up = 0, here = "";
    for (const part of path.split("\\")) {
      here += (here && "\\") + part;
      if (!known.has(here)) { known.set(here, tree.length); tree.push({ name: part, parent: up, size: 0, week: 0, by: [0, 0, 0] }); }
      up = known.get(here);
    }
    for (let i = up; ; i = tree[i].parent) { tree[i].size += size; tree[i].week += week; tree[i].by[verdict] += size; if (!i) break; }
    if (what) items.push({ cause: cause.id, name, what, path, verdict, why: [WHY[what]], warnings: more.warnings ?? [], agent: more.agent ?? null, size, kept: (more.kept ?? []).map(([n, g]) => [n, Math.round(g * GB)]), gone: false });
  }
  items.sort((a, b) => a.verdict - b.verdict || b.size - a.size).forEach((i, id) => (i.id = id));
  const ready = items.filter((i) => i.verdict === 0), used = tree[0].size, total = 1000202039296, hidden = Math.round(6.4 * GB);
  const scan = {
    version: 1, at, drive: "C", seconds: 21.4, total, free: total - used - hidden, files: 1284310, folders: 214877, hidden, refused: 214,
    periods: [{ at: at - 9 * 3600 }, { at: at - 26 * 3600 }, { at: at - 7 * DAY }], own: { days: 30, at: at - 30 * DAY }, causes, added, ready: ready.reduce((a, i) => a + i.size, 0), top: ready.slice(0, 6), items, tree,
  };
  const cleared = [[4, 18.6, 3], [12, 41.3, 5]].map(([ago, gb, places]) => ({ at: at - ago * DAY, bytes: Math.round(gb * GB), places }));
  const settings = {
    theme: "auto", scanOnOpen: false, tray: false, dailyScan: false, period: 2, days: 30, free: { gb: 100, on: true },
    projects: { "weather-app": { gb: 60, on: true }, "photo-tools": { gb: 30, on: true }, "recipe-site": { gb: 15, on: false } },
  };
  return { scan, cleared, settings };
};

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (!process.argv[2]) throw new Error("Usage: node tools/sample-data.mjs <folder>");
  const { scan, cleared, settings } = sample(Math.floor(Date.now() / 1000) - 240);
  const data = join(process.argv[2], "DiskPierData");
  mkdirSync(data, { recursive: true });
  writeFileSync(join(data, "last-scan-C.json"), JSON.stringify(scan));
  writeFileSync(join(data, "cleared.jsonl"), [...cleared].reverse().map((c) => JSON.stringify(c) + "\n").join(""));
  writeFileSync(join(data, "settings.json"), JSON.stringify(settings, null, 2));
  console.log(`Start DiskPier with LOCALAPPDATA set to ${resolve(process.argv[2])}`);
}

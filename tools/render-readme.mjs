// Draws the README, logo and marketing pictures in docs/images with Microsoft Edge, which
// Windows has.
// The window in them is the app's own page (src-tauri/ui) with the made-up scan from
// sample-data.mjs. No real scan is read. Usage: node tools/render-readme.mjs [name]
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { sample } from "./sample-data.mjs";

const root = fileURLToPath(new URL("..", import.meta.url)), out = join(root, "docs", "images"), only = process.argv[2];
const morning = new Date();
morning.setHours(10, 24, 0, 0);
const data = sample(Math.floor(morning / 1000));

// ---- Edge
const edge = [process.env["ProgramFiles(x86)"], process.env.ProgramFiles].map((p) => join(p ?? "", "Microsoft/Edge/Application/msedge.exe")).find(existsSync);
if (!edge) throw new Error("Microsoft Edge is not installed.");
const profile = mkdtempSync(join(tmpdir(), "diskpier-render-"));
const browser = spawn(edge, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "--hide-scrollbars", "--allow-file-access-from-files", "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const wait = async (f) => { for (let i = 0; i < 150; i++) { const got = await f(); if (got) return got; await sleep(100); } throw new Error("Edge took too long."); };
const port = await wait(() => { try { return readFileSync(join(profile, "DevToolsActivePort"), "utf8").split("\n")[0]; } catch { return null; } });
const target = await wait(async () => (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page"));
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((r) => (socket.onopen = r));
let last = 0;
const waiting = new Map();
socket.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { waiting.get(d.id)(d); waiting.delete(d.id); } else if (d.method === "Runtime.exceptionThrown") { console.error(d.params.exceptionDetails.exception?.description); process.exitCode = 1; } };
const send = (method, params = {}) => new Promise((ok, no) => { waiting.set(++last, (d) => (d.error ? no(new Error(`${method}: ${d.error.message}`)) : ok(d.result))); socket.send(JSON.stringify({ id: last, method, params })); });
const js = async (expression) => { const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description); return r.result.value; };
const view = (width, height, deviceScaleFactor = 2) => send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor, mobile: false });
const open = async (url) => { await send("Page.navigate", { url }); await wait(() => js(`document.readyState === "complete"`)); };
await send("Runtime.enable");
await send("Page.enable");

// ---- The app's page, with made-up answers in place of Rust
const stand = (d) => {
  const { scan, settings, cleared } = d, { items, tree, ...summary } = scan;
  const row = (id) => { const n = tree[id]; const verdict = [0, 1, 2].reduce((a, v) => (n.by[v] >= n.by[a] ? v : a), 0); return { id, name: n.name, size: n.size, week: n.week, by: n.by, verdict, more: tree.some((c, i) => i > id && c.parent === id), path: null }; };
  const path = (id) => (id ? (tree[id].parent ? path(tree[id].parent) + "\\" : "C:\\") + tree[id].name : "C:\\");
  const outcome = (id) => { const i = items[id]; return { id, bytes: i.size, kept: i.kept, problem: null }; };
  const after = (id) => ({ ...outcome(id), shared: 0, kept: items[id].kept.length, parts: [], unfinished: false });
  const bytes = (ids) => ids.reduce((a, id) => a + items[id].size, 0), update = { revision: 1, offer: null, job: null };
  let chosen = [];
  const answers = {
    start: () => ({ settings, drive: "C", drives: ["C"], clears: "C", startup: false, practice: false, first: null, version: "0.1.0", summary, cleared, updates: true, window: 1, update }),
    review: ({ cause }) => items.filter((i) => (cause == null ? i.verdict === 0 : i.cause === cause)),
    made_by: ({ agent }) => items.filter((i) => i.agent === agent),
    folders: ({ id }) => id == null ? row(0) : { rows: tree.map((_, i) => i).filter((i) => i && tree[i].parent === id).map(row).sort((a, b) => b.size - a.size), rest: 0 },
    find: ({ text }) => tree.map((_, i) => i).filter((i) => i && tree[i].name.toLowerCase().includes(text.toLowerCase())).map((i) => ({ ...row(i), path: path(i) })).sort((a, b) => b.size - a.size),
    check: ({ ids }) => { chosen = ids; return { token: 1, found: ids.map(outcome), bytes: bytes(ids), shared: 0 }; },
    clear: () => ({ outcomes: chosen.map(after), free: summary.free + bytes(chosen), gained: bytes(chosen) }),
    look_for_update: () => ({ ended: "skipped", update }),
    leftovers: () => ({ jobs: [], lost: [] }),
  };
  window.__TAURI__ = { core: { Channel: class {}, invoke: async (name, args = {}) => structuredClone(answers[name]?.(args) ?? null) } };
};
await send("Page.addScriptToEvaluateOnNewDocument", { source: `if (location.pathname.endsWith("/ui/index.html")) (${stand})(${JSON.stringify(data)});` });

const picture = async (clip) => (await send("Page.captureScreenshot", { format: "png", clip: clip && { ...clip, scale: 1 } })).data;
const app = async (theme, width, height, steps, element) => {
  await view(width, height);
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: theme }] });
  await open(pathToFileURL(join(root, "src-tauri/ui/index.html")).href);
  await wait(() => js(`typeof S !== "undefined" && !!S && !!document.querySelector("#main > *")`));
  await js(`(async () => { const click = async (q) => { document.querySelector(q).click(); await new Promise((r) => setTimeout(r, 120)); }; ${steps}; document.activeElement?.blur(); })()`);
  await sleep(250);
  const box = element && await js(`(() => { const r = document.querySelector(${JSON.stringify(element)}).getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; })()`);
  return `data:image/png;base64,${await picture(box)}`;
};

// ---- The frame around it
const drawing = (name) => readFileSync(join(root, `src-tauri/icons/${name}.svg`), "utf8");
const link = (svg) => `data:image/svg+xml;base64,${Buffer.from(svg).toString("base64")}`;
const [LOGO, SMALL, TRAY_LIGHT, TRAY_DARK] = ["icon", "icon-small", "tray-light", "tray-dark"].map((n) => link(drawing(n)));
const LOOK = {
  light: { page: "#eaf1fa", glow: "#bcd6f7", glow2: "#cbe6f5", warm: "#fbe6d2", ink: "#13202e", mute: "#47596b", line: "#1a2c4024", bar: "#f3f7fc", accent: "#27599a", card: "#ffffffcc", shadow: "0 26px 60px #1a2c4038" },
  dark: { page: "#0f1216", glow: "#28427d", glow2: "#1b456f", warm: "#5d483a", ink: "#eef5fb", mute: "#b3bfca", line: "#e8eef42b", bar: "#1a1d21", accent: "#a9cdf0", card: "#1c2026d9", shadow: "0 26px 60px #000a" },
};
const windowed = (image, style = "", title = "DiskPier") => `<div class="win" style="${style}"><div class="cap"><img src="${SMALL}">${title}<svg viewBox="0 0 92 12"><path d="M2 6h9M41 1.500h9v9h-9zM81 1.500l9 9M90 1.500l-9 9"/></svg></div><img src="${image}"></div>`;
const card = (n, title, text, image, extra = "") => `<div class="step"><div class="n"><i>${n}</i><div><b>${title}</b><span>${text}</span></div></div><img class="shot" src="${image}">${extra}</div>`;
const compose = async (name, theme, width, height, html, format = "webp", clear = false) => {
  const c = LOOK[theme];
  const page = `<!DOCTYPE html><meta charset="utf-8"><style>*{box-sizing:border-box;margin:0}html{color-scheme:${theme}}
body{width:${width}px;height:${height}px;overflow:hidden;position:relative;color:${c.ink};font:19px/1.45 "Segoe UI Variable Text","Segoe UI",sans-serif;background:radial-gradient(50% 80% at 18% 0%,${c.glow},transparent 75%),radial-gradient(48% 70% at 100% 100%,${c.glow2},transparent 75%),radial-gradient(28% 40% at 66% 96%,${c.warm},transparent 75%),${c.page}}
h1,h2{font-family:"Segoe UI Variable Display","Segoe UI",sans-serif;font-weight:650;letter-spacing:-.02em;line-height:1.08}h1{font-size:62px}h2{font-size:40px}
p{color:${c.mute}}.win{position:absolute;border-radius:12px;overflow:hidden;border:1px solid ${c.line};box-shadow:${c.shadow};background:${c.bar}}.win>img{display:block;width:100%}
.cap{display:flex;align-items:center;gap:9px;height:34px;padding:0 14px 0 12px;font-size:13px}.cap img{width:17px}.cap svg{margin-left:auto;width:92px;fill:none;stroke:${c.mute};stroke-width:1}
.steps{position:absolute;display:grid;gap:26px;align-items:start}.step{min-width:0}.n{display:flex;gap:13px;margin-bottom:16px}.n i{flex:none;display:grid;place-items:center;width:34px;height:34px;border-radius:50%;background:${c.accent};color:${theme === "light" ? "#fff" : "#0d1a28"};font:650 17px "Segoe UI"}.n b{display:block;font-size:21px;line-height:34px}.n span{display:block;font-size:16px;line-height:1.4;color:${c.mute}}
.shot{display:block;width:100%;border-radius:12px;border:1px solid ${c.line};box-shadow:${c.shadow}}
.toast{position:absolute;border-radius:9px;border:1px solid ${c.line};box-shadow:${c.shadow};background:${theme === "light" ? "#f7f7f8" : "#2b2d30"};padding:13px 17px 16px;font-size:16px;line-height:1.4;width:390px}.toast div{display:flex;align-items:center;gap:9px;font-size:13px;color:${c.mute};margin-bottom:9px}.toast div img{width:18px}.toast span{color:${c.mute}}${clear ? "body{background:none}" : ""}</style>${html}`;
  // GitHub takes a preview picture of up to 1 MB.
  await view(width, height, format === "png" ? 1 : 2);
  const file = join(profile, "page.html");
  writeFileSync(file, page);
  await open(pathToFileURL(file).href);
  await js(`Promise.all([...document.images].map((i) => i.decode()))`);
  await send("Emulation.setDefaultBackgroundColorOverride", clear ? { color: { r: 0, g: 0, b: 0, a: 0 } } : {});
  const shot = await send("Page.captureScreenshot", format === "webp" ? { format, quality: 88 } : { format });
  const to = join(out, `${name}.${format}`);
  mkdirSync(dirname(to), { recursive: true });
  writeFileSync(to, Buffer.from(shot.data, "base64"));
  console.log(`${name}.${format}  ${Math.round(Buffer.from(shot.data, "base64").length / 1024)} KB`);
};

// ---- The logo
// The harbor of the logo without its tile, over the whole picture. `x` is the middle of
// the pier, `y` the water, and `size` the width the tile would have.
const harbor = (width, height, x, y, size, lights = 5) => {
  const z = size / 96, svg = drawing("icon"), shape = (fill) => svg.match(new RegExp(`<path fill="${fill}"[^>]*/>`))[0];
  const wave = (top, step) => { let d = `M0 ${top}`; for (let at = 0, up = 1; at < width; at += step, up = -up) d += `q${step / 2} ${(-up * step) / 5} ${step} 0`; return `${d}V${height}H0Z`; };
  const light = [[0, 30], [1, 22], [2, 26], [3, 14], [4, 9]].slice(0, lights).map(([n, w]) => `<path d="M${x - (w * z) / 2} ${y + (9 + n * 6) * z}h${w * z}" stroke-opacity="${0.5 - n * 0.09}"/>`).join("");
  return `<svg style="position:absolute;inset:0" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">${svg.match(/<defs>[\s\S]*<\/defs>/)[0]}
<path fill="url(#night)" d="M0 0H${width}V${height}H0Z"/><path fill="url(#glow)" d="M0 0H${width}V${height}H0Z"/>
<g transform="translate(${x - 48 * z} ${y - 79.5 * z}) scale(${z})">${shape("url\\(#lamp\\)")}${shape("#8CC7F7")}${shape("#FFC98A")}</g>
<path fill="url(#water)" d="${wave(y, 12 * z)}"/><g stroke="#FFE3BD" stroke-width="${2 * z}" stroke-linecap="round">${light}</g></svg>`;
};
const words = (text, style) => `<div style="position:absolute;color:#fff;${style}">${text}</div>`;
const named = (size) => `<div style="display:flex;align-items:center;gap:${size * 0.3}px;font:600 ${size * 0.52}px 'Segoe UI Variable Display','Segoe UI'"><img src="${LOGO}" width="${size}">DiskPier</div>`;
// A drawing at 16 px, as Windows shows it.
const tiny = (image) => js(`(async () => { const i = new Image(); i.src = "${image}"; await i.decode(); const c = document.createElement("canvas"); c.width = c.height = 16; c.getContext("2d").drawImage(i, 0, 0, 16, 16); return c.toDataURL(); })()`);
const PARTS = [["The slice", "The space that is still free.", 361, 114], ["The night", "Files pile up while nobody is looking.", 440, 154], ["The disk", "The space in use. It rises over the harbor like a moon.", 345, 217], ["The pier", "One fixed place to look, the same one as in TextPier.", 417, 289], ["The water", "The tide. It comes in slowly, and so does a full drive.", 432, 383]];

// ---- The pictures
const ROOM = `document.body.insertAdjacentHTML("beforeend", "<style>dialog .in{max-height:none!important}dialog{width:470px!important}</style>")`;
const CHOOSE = `await click("[data-review=all]"); for (const id of [0, 1, 2]) await click('[data-pick="' + id + '"]')`;
const PICTURES = {
  banner: async (theme) => {
    const home = await app(theme, 1180, 860, "");
    const html = (w) => `<div style="position:absolute;left:64px;top:92px;width:430px"><div style="display:flex;align-items:center;gap:14px;margin-bottom:30px;font-size:25px;font-weight:600"><img src="${LOGO}" width="52">DiskPier</div><h1>What just filled your drive?</h1><p style="font-size:22px;margin-top:22px">Coding agents build all day and leave the files behind. See what grew, which project did it, and what can go.</p></div>${windowed(home, `left:548px;top:64px;width:${w}px`)}`;
    await compose(`readme-banner-${theme}`, theme, 1280, 620, html(860));
    if (theme === "light") await compose("social-preview", theme, 1280, 640, html(860), "png");
  },
  grew: async (theme) => compose(`readme-grew-${theme}`, theme, 1280, 960, windowed(await app(theme, 1180, 860, ""), "left:50px;top:36px;width:1180px")),
  clear: async (theme) => {
    const pick = await app(theme, 560, 640, CHOOSE), check = await app(theme, 700, 1300, `${ROOM}; ${CHOOSE}; await click("[data-do=preview]")`, "#dialog");
    const done = await app(theme, 700, 1300, `${ROOM}; ${CHOOSE}; await click("[data-do=preview]"); await click("[data-do=clear]")`, "#dialog");
    await compose(`readme-clear-${theme}`, theme, 1280, 610, `<div class="steps" style="left:44px;right:44px;top:44px;grid-template-columns:repeat(3,minmax(0,1fr))">${card(1, "Choose", "Only files that a tool can make again.", pick)}${card(2, "Check", "Every folder, and what stays in it.", check)}${card(3, "Done", "The space is back right away.", done)}</div>`);
  },
  map: async (theme) => compose(`readme-map-${theme}`, theme, 1280, 780, windowed(await app(theme, 1180, 680, `await click("[data-view=folders]"); await click("[data-layout=map]"); for (const n of ["Users", "sam"]) { const t = [...document.querySelectorAll("[data-tile]")].find((e) => e.title.startsWith(n + ":")); if (t) { t.click(); await new Promise((r) => setTimeout(r, 150)); } }`), "left:50px;top:32px;width:1180px")),
  limits: async (theme) => compose(`readme-limits-${theme}`, theme, 1280, 660, `${windowed(await app(theme, 980, 640, `settings.tray = true; await click("[data-view=limits]")`), "left:50px;top:44px;width:930px")}<div class="toast" style="right:44px;bottom:44px"><div><img src="${SMALL}">DiskPier</div><b>weather-app passed 60 GB</b><br><span>Its rebuildable files now take 74.3 GB.</span></div>`),
  ask: async (theme) => compose(`readme-ask-${theme}`, theme, 1280, 700, windowed(await app(theme, 1000, 600, `await click("[data-view=ask]"); await reply("What did Codex make?"); await reply("What grew this week?"); document.querySelector("#main").scrollTop = 0`), "left:140px;top:32px;width:1000px")),
  logo: async (theme) => {
    const c = LOOK[theme];
    const rows = PARTS.map(([name, text], n) => `<div style="position:absolute;left:600px;top:${52 + n * 76}px;width:560px"><b style="font-size:22px">${name}</b><p style="font-size:18px">${text}</p></div>`).join("");
    const lines = PARTS.map(([, , x, y], n) => `<path d="M584 ${68 + n * 76}H520L${x} ${y}"/><circle cx="${x}" cy="${y}" r="5" fill="${c.ink}" stroke="#fff" stroke-width="2"/>`).join("");
    await compose(`logo/parts-${theme}`, theme, 1200, 450, `<img src="${LOGO}" width="380" style="position:absolute;left:100px;top:35px"><svg style="position:absolute;inset:0" width="1200" height="450" fill="none" stroke="${c.ink}" stroke-width="2">${lines}</svg>${rows}`);
    const pixels = (image, style = "") => `<img src="${image}" style="width:192px;height:192px;image-rendering:pixelated;${style}">`;
    const box = (image, name, text) => `<div style="background:${c.card};border:1px solid ${c.line};border-radius:14px;padding:28px 20px 22px;text-align:center"><div style="height:192px">${image}</div><b style="display:block;margin-top:18px;font-size:21px">${name}</b><p style="font-size:17px">${text}</p></div>`;
    const [large, small, light, dark] = [await tiny(LOGO), await tiny(SMALL), await tiny(TRAY_LIGHT), await tiny(TRAY_DARK)];
    await compose(`logo/small-${theme}`, theme, 1200, 420, `<div style="position:absolute;inset:36px 44px;display:grid;grid-template-columns:repeat(4,1fr);gap:24px">${box(pixels(large), "Large, shrunk", "The disk turns soft")}${box(pixels(small), "Small drawing", "The slice stays apart")}${box(pixels(dark, "background:#1b1d22;border-radius:10px"), "Dark taskbar", "Sand")}${box(pixels(light, "background:#e6ecf5;border-radius:10px"), "Light taskbar", "Navy")}</div>`);
  },
  marketing: async (theme) => {
    await compose(`marketing/name-${theme}`, theme, 640, 200, `<div style="position:absolute;left:28px;top:28px">${named(144)}</div>`, "png", true);
    if (theme === "dark") return;
    const grew = await app("light", 1180, 860, "");
    await compose("marketing/header", "dark", 1500, 500, `${harbor(1500, 500, 1130, 400, 440)}${words(`${named(64)}<h1 style="margin-top:34px">What just filled<br>your drive?</h1>`, "left:90px;top:96px")}`, "png");
    await compose("marketing/square", "dark", 1080, 1080, `${harbor(1080, 1080, 540, 860, 760, 2)}${words(`<h1 style="font-size:76px">Know when your drive<br>is coming in full.</h1>`, "left:80px;right:80px;top:76px;text-align:center")}${words("DiskPier", "left:0;right:0;bottom:34px;text-align:center;font:600 34px 'Segoe UI Variable Display','Segoe UI'")}`, "png");
    await compose("marketing/wide", "dark", 1600, 900, `${harbor(1600, 900, 330, 800, 560)}${words(`${named(60)}<h1 style="margin-top:28px;font-size:58px">See what grew,<br>and which project did it.</h1>`, "left:700px;top:70px")}${windowed(grew, "left:700px;top:340px;width:1000px;color:#13202e;background:#f3f7fc")}`, "png");
  },
};
try {
  for (const [name, make] of Object.entries(PICTURES)) if (!only || only === name) for (const theme of ["light", "dark"]) await make(theme);
} finally {
  await send("Browser.close").catch(() => {});
  if (browser.exitCode == null) await Promise.race([new Promise((r) => browser.once("exit", r)), sleep(5000)]);
  for (let i = 0; i < 10; i++) { try { rmSync(profile, { recursive: true, force: true }); break; } catch { await sleep(300); } }
}
process.exit();

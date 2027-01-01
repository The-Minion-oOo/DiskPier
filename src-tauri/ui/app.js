"use strict";
const { invoke, Channel } = window.__TAURI__.core;
const $ = (s) => document.querySelector(s);

// ---- Building HTML. Everything put into h`...` is escaped, unless h made it.
class Html { constructor(text) { this.text = text; } }
const ESC = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
const part = (v) => v instanceof Html ? v.text : Array.isArray(v) ? v.map(part).join("")
  : v == null || v === false ? "" : String(v).replace(/[&<>"']/g, (c) => ESC[c]);
const h = (text, ...values) => new Html(text.reduce((out, t, i) => out + part(values[i - 1]) + t));

// ---- Words and numbers
const TB = 2 ** 40, GB = 2 ** 30, MB = 2 ** 20, DAYS = 182;
const VERDICT = ["Rebuildable", "Your call", "Keep"];
const PERIOD = ["today", "since your last scan", "this week"], OWN = 3;
const during = (p, n = settings.days) => PERIOD[p] ?? `in the last ${n} days`;
// Growth over a period. The person's own number of days is measured by the next scan. Until
// then, and for any other number, file dates have to do.
const measured = (p, n = settings.days) => (p !== OWN ? S.periods[p]?.at : S.own?.days === n ? S.own.at : null) ?? null;
const grown = (c, p, n = settings.days) => (p !== OWN ? c.grown[p] : measured(p, n) ? c.own : sum(c.days.slice(0, n)));
const sum = (list, f = (x) => x) => list.reduce((s, x) => s + f(x), 0);
const size = (b) => {
  const n = Math.abs(b) / GB;
  if (n >= 999.5) return (n / 1024).toFixed(2) + " TB";
  if (n >= 99.95) return Math.round(n) + " GB";
  if (n >= 0.095) return (Math.round(n * 10) / 10).toLocaleString("en-US") + " GB";
  return b ? Math.max(1, Math.round(Math.abs(b) / MB)) + " MB" : "0 GB";
};
const change = (b) => (Math.abs(b) < MB ? "–" : (b < 0 ? "−" : "+") + size(b));
const percent = (a, b) => { const p = b ? (a / b) * 100 : 0; return p > 0 && p < 1 ? "<1%" : Math.round(p) + "%"; };
const count = (n, one, many) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
const day = (ago, style = { month: "short", day: "numeric" }) => {
  const d = new Date(S.at * 1000);
  d.setDate(d.getDate() - ago);
  return d.toLocaleDateString("en-US", style);
};
const when = (at) => {
  const d = new Date(at * 1000), time = d.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  const today = new Date().toDateString() === d.toDateString();
  const year = d.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
  return (today ? "today" : d.toLocaleDateString("en-US", { month: "short", day: "numeric", year })) + " at " + time;
};
// Dates in a scan count back from the day it was made.
const isToday = () => midnight(S.at) === midnight(Date.now() / 1000);
const isOld = () => Date.now() / 1000 - S.at > 86400;
const label = (v) => h`<span class="v v${v}">${VERDICT[v]}</span>`;
// Download caches have no project, so their name says it all.
const titled = (i) => (i.name === i.what ? i.what : `${i.name}: ${i.what}`);
const nearby = (i) => { const up = i.path.split("\\").at(-2); return i.name === i.what ? "" : i.what + (i.name.startsWith(up) ? "" : ` in ${up}`); };
// Names for a list. Where two would read the same, their folders tell them apart.
const names = (list) => {
  const short = list.map((i) => (i.name === i.what ? i.what : `${i.name}: ${nearby(i)}`));
  return short.map((n, k) => (short.indexOf(n) === short.lastIndexOf(n) ? n : `${n}, ${list[k].path}`));
};
const folderCount = (n) => count(n, "folder", "folders");
const mostly = (by) => by.indexOf(Math.max(...by));

// ---- What the page is showing
let S = null;            // the last scan's summary
let settings, drive, drives = [], clears, startup, practice, version, cleared = [];
let view = "home", from = "home", cause = null, period = 2, chart = "days";
let one = null;         // a day chosen in the chart, as days before the scan
let items = [], picked = new Set(), why = new Set();
let layout = "list", query = "", found = null, open = new Set([0]), kids = new Map(), top_ = null, mapAt = [];
let scanning = null;     // null, or { folders, labels, stopping }
let scanRun = null;      // settles when the running scan has ended
let plan = null;         // what the last check approved
let keeps = [];          // the long lists of what stays in the folders of that plan
let dialog = 0;          // goes up with each preview, so Rust knows which one is meant
let busy = "";           // "check", or "clear" while files are being deleted
let halted = false;      // Stop was pressed
let again = false;       // scan once the dialog is closed
let offered = null;      // the newest thing Rust said about updates
let updates = false;     // whether this build can update itself
let page;                // this window's number, for Rust

const TOAST = $("#toast");
let hushing;
/** `brief` is for good news, which goes away by itself. */
const say = (text, brief) => {
  TOAST.innerHTML = h`<p>${text}</p><button aria-label="Close" data-do="hush">×</button>`.text;
  // Behind an open dialog, it could be neither read nor closed.
  ($("#dialog").open ? $("#dialog") : document.body).append(TOAST);
  TOAST.hidden = false;
  clearTimeout(hushing);
  const hush = () => { if (TOAST.matches(":hover,:focus-within")) hushing = setTimeout(hush, 2000); else TOAST.hidden = true; };
  if (brief) hushing = setTimeout(hush, 6000);
};
const ask = async (name, args) => {
  try { return await invoke(name, { at: S?.at, ...args }); } catch (e) { say(String(e)); return undefined; }
};

// Folders are first moved to DiskPier's own folder, so only that drive can be cleared.
const can = () => S.drive === clears;
const ONLY = () => (/^[A-Z]$/.test(clears ?? "") ? `on ${clears}:` : "on the drive that holds its data");

// ---- The first page
const colours = () => {
  // By name, so a cause keeps its colour when the period or the order changes.
  const month = (c) => sum(c.days.slice(0, 30));
  const five = S.causes.filter((c) => month(c) >= 50 * MB).sort((a, b) => month(b) - month(a)).slice(0, 5).sort((a, b) => a.name.localeCompare(b.name));
  return new Map(five.map((c, i) => [c.id, i + 1]));
};
const tone = (c) => `var(--c${S.colour.get(c.id) ?? 0})`;
const full = () => {
  const week = sum(S.causes, (c) => c.grown[2]);
  if (week < 0.35 * GB) return null;
  return S.free / (week / 7);
};
const fullIn = (d) => d == null ? "Not filling up" : d > 365 ? "Over a year" : d > 60 ? `${Math.round(d / 30)} months` : count(Math.max(1, Math.round(d)), "day", "days");
const inDays = (ago, c) => c.days[ago] ?? 0;
const tipFor = (ago) => {
  const big = S.causes.filter((c) => inDays(ago, c) >= 50 * MB).sort((a, b) => inDays(ago, b) - inDays(ago, a));
  return `${day(ago, { weekday: "short", month: "short", day: "numeric" })}: ${size(S.day[ago])}\n`
    + [...big.slice(0, 4).map((c) => `${c.name}  ${size(inDays(ago, c))}`), S.day[ago] >= MB && ago !== one && "Click to list everything"].filter(Boolean).join("\n");
};
// How many of the chart's days a period covers.
const midnight = (at) => new Date(at * 1000).setHours(0, 0, 0, 0);
const days = (p) => (p === OWN ? settings.days : p === 0 ? 1 : p === 2 ? 7 : Math.min(30, Math.round((midnight(S.at) - midnight(S.periods[1]?.at ?? S.at)) / 864e5) + 1));
const bars = () => {
  if (!S.day.slice(0, 30).some((b) => b > 0)) return h`<p class="mute">Nothing that is still there was added in these 30 days.</p>`;
  const most = Math.max(...S.day.slice(0, 30), MB);
  const unit = most >= TB ? TB : most >= GB ? GB : MB, m = most / unit, ten = 10 ** Math.floor(Math.log10(m));
  const step = [0.2, 0.5, 1, 2, 5].map((s) => s * ten).find((s) => m / s <= 5);
  const lines = Math.ceil(m / step), top = lines * step * unit;
  const shown = S.causes.filter((c) => S.colour.has(c.id)).sort((a, b) => S.colour.get(b.id) - S.colour.get(a.id));
  const marked = days(period);
  const name = (n) => `${+(n * step).toFixed(1)} ${unit === TB ? "TB" : unit === GB ? "GB" : "MB"}`;
  return h`<div class="plot num">${Array.from({ length: lines + 1 }, (_, n) => h`<hr style="bottom:${(n / lines) * 100}%"><em style="bottom:${(n / lines) * 100}%">${name(n)}</em>`)}
<div class="cols" tabindex="0" role="group" data-days="30" aria-label="Added each day for 30 days. The most in one day was ${size(most)}. Use the arrow keys to read each day, and Enter to list what was added on it.">${Array.from({ length: 30 }, (_, i) => {
    const ago = 29 - i, other = S.day[ago] - sum(shown, (c) => inDays(ago, c));
    const piece = (bytes, colour) => bytes / top >= 0.003 && h`<i style="height:${(bytes / top) * 100}%;background:${colour}"></i>`;
    return h`<div class="col${ago >= marked ? " off" : ""}${ago === one ? " sel" : ""}" data-ago="${ago}">${piece(other, "var(--c0)")}${shown.map((c) => piece(inDays(ago, c), tone(c)))}${ago % 7 === 0 && h`<span>${ago || !isToday() ? day(ago) : "Today"}</span>`}</div>`;
  })}</div></div>
<div class="legend">${[...shown].reverse().map((c) => h`<span><i class="dot" style="background:${tone(c)}"></i>${c.name}</span>`)}<span><i class="dot"></i>Everything else</span></div>`;
};
const heat = () => {
  const real = S.day.filter((b) => b >= 50 * MB).sort((a, b) => a - b);
  const cut = [0.25, 0.5, 0.8].map((q) => real[Math.floor(real.length * q)] ?? Infinity);
  const level = (b) => (b < 50 * MB ? 0 : 1 + cut.filter((c) => b >= c && c > real[0]).length);
  const first = new Date(S.at * 1000);
  first.setDate(first.getDate() - DAYS + 1);
  const gap = first.getDay(), weeks = Math.ceil((DAYS + gap) / 7), months = [];
  for (let w = 0, last = -1; w < weeks; w++) {
    const ago = DAYS - 1 - Math.max(0, w * 7 - gap), month = +day(ago, { month: "numeric" });
    if (month !== last && w < weeks - 2) months.push([w, day(ago, { month: "short" })]);
    last = month;
  }
  if (months[1]?.[0] < 3) months.shift();
  return h`<div class="heat" tabindex="0" role="group" data-days="${DAYS}" aria-label="Added each day for 26 weeks. The most in one day was ${size(Math.max(...S.day))}. Use the arrow keys to read each day, and Enter to list what was added on it.">${Array(gap).fill(h`<i class="x"></i>`)}${Array.from({ length: DAYS }, (_, i) => h`<i class="l${level(S.day[DAYS - 1 - i])}${DAYS - 1 - i === one ? " sel" : ""}" data-ago="${DAYS - 1 - i}"></i>`)}</div>
<div class="months">${months.map(([w, m]) => h`<span style="left:${(w / weeks) * 100}%">${m}</span>`)}</div>`;
};
const spark = (c) => {
  const weeks = Array.from({ length: 26 }, (_, w) => sum(c.days.slice((25 - w) * 7, (26 - w) * 7)));
  const most = Math.max(...weeks, MB);
  const d = "M" + weeks.map((v, i) => `${i * 4} ${(19 - Math.sqrt(v / most) * 18).toFixed(1)}`).join("L");
  return h`<svg viewBox="0 0 100 20" preserveAspectRatio="none" aria-hidden="true"><path d="${d}" style="stroke:${tone(c)}"/></svg>`;
};
let all = false;
const home = () => {
  const since = measured(period), by = (c) => grown(c, period);
  const moved = S.causes.filter((c) => Math.abs(by(c)) >= 50 * MB).sort((a, b) => by(b) - by(a));
  const total = sum(S.causes, by), first = moved[0], left = full();
  const most = Math.max(...moved.map((c) => Math.abs(by(c))), MB);
  const n = days(period);
  const peak = S.day.slice(0, n).reduce((best, b, i, a) => (b > a[best] ? i : best), 0);
  const title = first && by(first) > 0 ? `${first.name} ${since ? "grew by" : "added"} ${size(by(first))} ${during(period)}.` : `Nothing grew much ${during(period)}.`;
  const pace = left == null ? `At this week's pace, ${S.drive}: isn't filling up.` : `At this week's pace, ${S.drive}: is full in ${left > 365 ? "over a year" : "about " + fullIn(left)}.`;
  const old = isOld() ? `This scan is from ${when(S.at)}, so “today” and “this week” mean then. ` : "";
  const how = old + (since ? `Compared with your scan ${when(since)}.` : period === OWN && S.own?.days !== settings.days ? "Estimated from file dates. The next scan compares with an older one if it can." : "Estimated from file dates until there are older scans to compare with.");
  // The list below the chart: what changed in the period, or what was added on a chosen day.
  const daily = one != null, value = daily ? (c) => inDays(one, c) : by;
  const listed = daily ? S.causes.filter((c) => value(c) >= MB).sort((a, b) => value(b) - value(a)) : moved;
  const longest = daily ? Math.max(...listed.map(value), MB) : most, rows = all ? listed : listed.slice(0, 10);
  const totals = sum(S.added);
  return h`<div class="pad"><div class="lead"><div><h1>${title}</h1><p>${pace} ${how}</p></div>
<div class="seg" role="group" aria-label="Period">${["Today", "Since last scan", "This week"].map((t, i) => S.periods[i] && h`<button data-period="${i}" aria-pressed="${String(period === i)}">${t}</button>`)}${period === OWN ? h`<label class="own">Last <input type="number" id="days" min="2" max="${DAYS}" step="1" value="${settings.days}" aria-label="Number of days, from 2 to ${DAYS}"> days</label>` : h`<button data-period="${OWN}" title="Choose your own number of days">${settings.days} days…</button>`}</div></div>
<div class="strip num">
<div><b>${change(total)}</b><span>${during(period)}</span></div>
<div><b>${size(S.free)}</b><span>free of ${size(S.total)}</span></div>
<div><b>${fullIn(left)}</b><span>${left == null ? "at this week's pace" : `until ${S.drive}: is full${isOld() ? `, as of ${day(0)}` : ""}`}</span></div>
<div><b>${size(S.day[peak])}</b><span>${!S.day[peak] ? "most in one day" : n === 1 ? "added so far today" : "busiest day: " + (peak ? day(peak, n <= 7 ? { weekday: "long" } : undefined) : "today")}</span></div></div>
<div class="home"><section class="ch"><div class="sh"><h2>${chart === "days" ? "Added each day and still on disk" : "Added in the last 26 weeks"}</h2>${chart === "weeks" && h`<div class="scale" aria-hidden="true">Less<i></i><i class="l1"></i><i class="l2"></i><i class="l3"></i><i class="l4"></i>More</div>`}
<div class="seg" role="group" aria-label="Chart"><button data-chart="days" aria-pressed="${String(chart === "days")}">30 days</button><button data-chart="weeks" aria-pressed="${String(chart === "weeks")}">26 weeks</button></div></div>${chart === "days" ? bars() : heat()}</section>
<aside class="side"><div class="sh"><h2>${can() ? "Ready to clear" : "Can be rebuilt"}</h2><b class="num">${size(S.ready)}</b></div>
<ul>${S.top.map((i) => h`<li title="${i.path}"><span>${i.name}</span><span class="num">${size(i.size)}</span><small>${[nearby(i), i.kept.length ? "some files kept" : ""].filter(Boolean).join(", ")}</small></li>`)}${!S.top.length && h`<li>Nothing to clear</li>`}</ul>
${S.top.length > 0 && h`<button class="btn pri" data-review="all">${can() ? "Review" : "See the list"}</button>`}
<section><h2>What was added this week</h2><div class="split" aria-hidden="true">${S.added.map((b, v) => b / totals > 0.002 && h`<i style="flex:${b / totals};background:var(--v${v})"></i>`)}</div>
${S.added.map((b, v) => h`<div class="k">${label(v)}<span class="gb">${size(b)}</span><span class="gb mute">${percent(b, totals)}</span></div>`)}</section></aside>
<section class="st">${daily && h`<div class="sh day"><h2>Added ${one || !isToday() ? `on ${day(one, { weekday: "long", month: "long", day: "numeric" })}` : "today"}: ${size(S.day[one])}</h2><button class="lnk" data-do="period">Show ${during(period)} again</button></div>`}<div class="rw th"><span></span><span>Project or source</span><span>26 weeks</span><span></span><span class="gb">Size</span><span class="gb">${daily ? "Added" : "Change"}</span><span>Mostly</span></div>
${rows.map((c) => h`<button class="rw" data-review="${c.id}"><i class="dot" style="background:${tone(c)}"></i><b title="${c.name}">${c.name}</b>${spark(c)}<span class="hb"><i style="width:${(Math.abs(value(c)) / longest) * 100}%;background:${tone(c)}"></i></span><span class="gb mute">${size(c.size)}</span><span class="gb">${change(value(c))}</span>${label(mostly(c.by))}</button>`)}
${listed.length > rows.length && h`<button class="lnk" data-do="all" data-after="${rows.length}">Show ${listed.length - rows.length} more</button>`}
${daily && listed.length > 0 && h`<p class="mute sm" style="padding:10px 0">Only files that are still there count.</p>`}${!listed.length && h`<p class="mute" style="padding:12px 0">${daily ? "Nothing of 1 MB or more that is still there was added on this day." : "No project changed by more than 50 MB."}</p>`}</section></div></div>`;
};

const chooseDay = (ago) => {
  one = ago === one ? null : ago;
  all = false;
  draw("[data-days]");
  if (one != null) $(`[data-days] [data-ago="${one}"]`)?.classList.add("at");
  $(".st .rw")?.scrollIntoView({ block: "nearest" });
};

// ---- One cause, or everything that can be cleared
const review = () => {
  const c = cause == null ? null : S.causes.find((x) => x.id === cause);
  const rows = items.filter((i) => i.verdict < 2), keep = items.filter((i) => i.verdict === 2);
  const chosen = items.filter((i) => picked.has(i.id)), any = items.some((i) => i.verdict === 0);
  const rest = c ? Math.max(0, c.size - sum(rows, (i) => i.size)) : 0;
  return h`<div class="pad"><button class="lnk" data-view="${from}" style="text-decoration:none">← ${TABS.find(([k]) => k === from)[1]}</button>
<h1>${c ? c.name : "Everything that can be rebuilt"}</h1>
<p class="mute" style="margin-top:4px">${c ? `${size(c.size)} in total.` : "Build files, packages and download caches from all your projects."}</p>
${any && !can() && h`<div class="box">DiskPier only clears folders ${ONLY()}. On ${S.drive}: it shows you what can be rebuilt, so you can decide yourself.</div>`}
${any && can() && h`<label class="all"><input type="checkbox" data-do-all ${picked.size > 0 && picked.size === items.filter((i) => i.verdict === 0).length && new Html("checked")}> Choose all</label>`}
<ul class="list">${rows.map((i) => h`<li><div class="it">${i.verdict === 0 && can() ? h`<input type="checkbox" id="pick${i.id}" data-pick="${i.id}" aria-label="Choose ${titled(i)}, ${size(i.size)}" ${picked.has(i.id) && new Html("checked")}>` : h`<span></span>`}
<div>${((name) => i.verdict === 0 && can() ? h`<label for="pick${i.id}">${name}</label>` : name)(h`<b>${c ? i.what : titled(i)}</b><span class="path">${i.path}</span>`)}${i.warnings.length > 0 && h`<div>${flags(i)}</div>`}</div>${label(i.verdict)}<span class="gb"><b>${size(i.size)}</b></span>
<button class="lnk" data-why="${i.id}" aria-expanded="${String(why.has(i.id))}" aria-label="${why.has(i.id) ? "Hide" : "Why"}: ${titled(i)}">${why.has(i.id) ? "Hide" : "Why?"}</button></div>
${why.has(i.id) && h`<div class="why"><ul>${i.why.map((w) => h`<li>${w}</li>`)}${i.agent && h`<li>Made with ${i.agent}.</li>`}
${i.kept.length > 0 && h`<li>${count(i.kept.length, "thing", "things")} inside stay: ${i.kept.slice(0, 5).map((k) => k[0]).join(", ")}${i.kept.length > 5 && ` and ${i.kept.length - 5} more`}</li>`}</ul>
<button class="btn" data-show="${i.id}">Show in File Explorer</button> <button class="lnk" data-do="wrong">Report a wrong label</button></div>`}</li>`)}</ul>
${c && rest >= MB && h`<div class="box">${label(2)} <b style="margin-left:8px">${size(rest)}</b><p style="margin-top:4px">${keep[0] ? keep[0].why.join(" ") : "Everything else here, such as your own files, code and Git history. DiskPier never clears these."}</p></div>`}
${rows.length > 0 && !any && h`<p class="mute" style="margin-top:16px">DiskPier only clears rebuildable files. For these, choose <b>Why?</b>, open the folder and decide yourself.</p>`}
</div>${any && can() && h`<div class="foot"><span class="num"><b>${size(sum(chosen, (i) => i.size))}</b> chosen</span><span class="mute sm">Nothing is cleared until you have seen the preview.</span><button class="btn pri" data-do="preview" ${!chosen.length && new Html("disabled")}>Preview</button></div>`}`;
};

// ---- Clearing. The page sends numbers. Rust checks them, and clears only what passed.
const modal = (html) => {
  const box = $("#dialog");
  box.innerHTML = html.text;
  if (!box.open) box.showModal();
  box.querySelector("[autofocus]")?.focus();
};
const working = (title, text, done, all, stop) => modal(h`<div class="in"><h2 id="dialog-title">${title}</h2><p class="mute" id="step" role="status">${text}</p>
<div class="meter" style="margin-top:14px"><i id="done" style="width:${(done / all) * 100}%"></i></div></div><div class="acts"><button class="btn" data-do="halt" autofocus>${stop}</button></div>`);
const moved = (text, done, all) => {
  if (!$("#step")) return;
  $("#step").textContent = text;
  $("#done").style.width = (done / all) * 100 + "%";
};
const byName = (list) => Object.entries(Object.groupBy(list, (o) => items.find((i) => i.id === o.id).name))
  .map(([name, of]) => [name, of, sum(of, (o) => o.bytes)]).sort((a, b) => b[2] - a[2]);
const pathOf = (o) => items.find((i) => i.id === o.id).path;
const flags = (i) => i.warnings.map((w) => h`<span class="flag">${w}</span>`);
const more = (kept) => kept.length > 5 && h`<details data-kept><summary>Show all ${kept.length.toLocaleString("en-US")}</summary><span class="path all"></span></details>`;
const groups = (list, warn) => byName(list).map(([name, of, all]) => h`<div class="group"><b>${name}</b><b class="gb">${size(all)}</b>${of.map((o) => h`<span class="path">${pathOf(o)}${warn && h` ${flags(items.find((i) => i.id === o.id))}`}</span><span class="gb mute">${size(o.bytes)}</span>`)}</div>`);
const skipped = (list) => list.map((o) => h`<div class="group"><span class="path">${pathOf(o)}</span><span></span><span class="sm">${o.problem}</span></div>`);
const failure = (e) => { busy = ""; modal(h`<div class="in"><h2 id="dialog-title">That didn't work</h2><p>${String(e)}</p></div><div class="acts"><button class="btn" data-do="close" autofocus>Close</button></div>`); };

const preview = async () => {
  const ids = [...picked], at = S.at;
  plan = null;
  halted = false;
  dialog++;
  working(`Checking ${folderCount(ids.length)}`, "Nothing is being changed.", 0, ids.length, "Cancel");
  busy = "check";
  if (scanning) {
    // A scan and a clearing would get in each other's way. It starts again afterwards.
    again = true;
    stopScan();
    await scanRun;
    if (S.at !== at) return failure("A new scan has just finished. Choose again what to clear.");
    if (halted) { busy = ""; return $("#dialog").close(); }
  }
  const news = new Channel();
  news.onmessage = (n) => moved(`${n} of ${ids.length} checked. Nothing is being changed.`, n, ids.length);
  let got;
  try { got = await invoke("check", { at, ids, dialog, progress: news }); } catch (e) { return failure(e); }
  busy = "";
  if (!got || halted) return $("#dialog").close();
  const ok = got.found.filter((o) => !o.problem), no = got.found.filter((o) => o.problem), g = got.bytes;
  const kept = ok.filter((o) => o.kept.length), { shared } = got;
  plan = ok.length ? { token: got.token, n: ok.length } : null;
  keeps = kept.filter((o) => o.kept.length > 5);
  modal(h`<div class="in"><h2 id="dialog-title">${ok.length ? `Clear ${size(g)}?` : "Nothing can be cleared right now"}</h2>
${ok.length > 0 && h`<p class="mute">${S.drive}: would have about ${size(S.free + g)} free.</p><p style="margin-top:10px"><b>This can't be undone.</b> These files don't go to the Recycle Bin. They come back when you build or install again, so the next build is slower.</p>${no.length > 0 && h`<p class="mute" style="margin-top:10px">${folderCount(no.length)} will be skipped. The end of this list says why.</p>`}
<h3>Will be deleted for good</h3>${groups(ok, true)}`}
${kept.length > 0 && h`<h3>Will stay</h3>${kept.map((o) => h`<div class="group"><span class="path">${pathOf(o)}</span><span></span><span class="sm">${o.kept.slice(0, 5).map((k) => k[0]).join(", ")}${o.kept.length > 5 && ` and ${o.kept.length - 5} more`}${more(o.kept)}</span></div>`)}`}
${no.length > 0 && h`<h3>Will be skipped</h3>${skipped(no)}`}
${shared > 0 && h`<h3>Good to know</h3><p>${size(shared)} more is shared with other folders, so clearing it frees no space.</p>`}</div>
<div class="acts"><button class="btn" data-do="close" autofocus>${ok.length ? "Cancel" : "Close"}</button>${ok.length > 0 && h`<button class="btn pri" data-do="clear">Clear ${size(g)}</button>`}</div>`);
};
const clear = async () => {
  if (!plan || busy) return;
  const { token, n } = plan;
  plan = null;
  busy = "clear";
  const news = new Channel();
  news.onmessage = (k) => moved(`${k} of ${n} done.`, k, n);
  working("Clearing", `0 of ${n} done.`, 0, n, "Stop after this folder");
  let got;
  try { got = await invoke("clear", { token, dialog, progress: news }); } catch (e) { again = true; return failure(e); }
  busy = "";
  again = true;
  const { whole, half, alone, bytes, shared, open } = Result.sort(got.outcomes);
  const kept = sum([...whole, ...half], (o) => o.kept);
  // What was deleted is counted from the files. The free space is what Windows says, and
  // everything else on the PC changes that too.
  const other = Math.abs(got.gained - bytes) > Math.max(50 * MB, bytes / 20);
  modal(h`<div class="in"><h2 id="dialog-title">${Result.title(got.outcomes, size)}</h2><p class="mute">${S.drive}: now has ${size(got.free)} free.${other && ` That is ${size(got.gained)} ${got.gained < 0 ? "less" : "more"} than before, because other programs use the drive too.`}${got.outcomes.length < n && ` You stopped it, so ${count(n - got.outcomes.length, "folder was", "folders were")} left alone.`}</p>
${shared > 0 && h`<p style="margin-top:10px">${size(shared)} of what was deleted is still used elsewhere under another name, so that space isn't free.</p>`}
${got.unsaved && h`<p style="margin-top:10px"><b>The new sizes couldn't be saved.</b> ${got.unsaved} What was cleared is gone either way. DiskPier scans again once you close this.</p>`}
${kept > 0 && h`<p style="margin-top:10px">${count(kept, "thing", "things")} of yours stayed where ${kept === 1 ? "it was" : "they were"}.</p>`}
${whole.length > 0 && h`<h3>Deleted</h3>${groups(whole)}`}${half.length > 0 && h`<h3>Only partly deleted</h3>${half.map((o) => h`<div class="group"><span class="path">${pathOf(o)}</span><span class="gb mute">${size(o.bytes)}</span><span class="sm">${o.parts.map((p) => h`${Result.part(p, size)}<br>`)}${o.problem}</span></div>`)}`}${alone.length > 0 && h`<h3>Left alone</h3>${skipped(alone)}`}</div>
<div class="acts"><button class="btn pri" data-do="${open ? "settle" : "close"}" autofocus>${open ? "Sort it out" : "Done"}</button></div>`);
  // Behind the dialog, what was cleared is already gone from the lists.
  await refresh("home");
};
// A clearing that a crash or power cut interrupted.
const settleUp = async () => {
  let left;
  try { left = await invoke("leftovers", { dialog: ++dialog }); } catch (e) { say(String(e)); return false; }
  if (!left.jobs.length && !left.lost.length) return false;
  const undo = left.jobs.some((j) => !j.deleting || !j.finish), finish = left.jobs.some((j) => j.finish);
  modal(h`<div class="in"><h2 id="dialog-title">${left.jobs.length ? "A clearing was interrupted" : "DiskPier found something it can't place"}</h2>
${left.jobs.length > 0 && h`<p>${finish && "Finishing deletes only what the preview showed. Your own files, and anything that was saved or changed since, go back to where the folder was. "}${undo && "Putting back deletes nothing."}</p>
${left.jobs.map((j, i) => h`<div class="group"><span class="path">${j.path}</span><button class="btn" data-job="${i}" aria-label="Show what is left of ${j.path} in File Explorer">Show</button><span class="sm">${Result.state(j)}.</span></div>`)}`}
${left.lost.length > 0 && h`<h3>Left alone</h3><p>DiskPier moved these aside but has lost its note about them. It never deletes them by itself. Look inside before you decide.</p>${left.lost.map((p, i) => h`<div class="group"><span class="path">${p}</span><button class="btn" data-lost="${i}" aria-label="Show ${p} in File Explorer">Show</button></div>`)}`}</div>
<div class="acts"><button class="btn" data-do="close" autofocus>${left.jobs.length ? "Later" : "Close"}</button>${undo && h`<button class="btn${!finish && " pri"}" data-settle="undo">Put back</button>`}${finish && h`<button class="btn pri" data-settle="finish">Finish clearing</button>`}</div>`);
  return true;
};
const settle = async (undo) => {
  busy = "clear";
  modal(h`<div class="in"><h2 id="dialog-title">${undo ? "Putting folders back" : "Finishing"}</h2><div class="meter wait" style="margin-top:14px"><i></i></div></div>`);
  let problem, kept = [];
  try { kept = await invoke("settle", { undo, dialog }); } catch (e) { problem = e; }
  busy = "";
  again = true;
  ({ cleared } = await invoke("start"));
  if (problem) return failure(problem);
  if (await settleUp()) return;
  if (!kept.length) { $("#dialog").close(); return say(undo ? "The folders are back where they were." : "The clearing is finished."); }
  modal(h`<div class="in"><h2 id="dialog-title">The clearing is finished</h2><p>These stayed. They are yours, or were saved or changed after the preview.</p>${kept.slice(0, 20).map((p) => h`<div class="group"><span class="path">${p}</span></div>`)}${kept.length > 20 && h`<p class="mute">And ${kept.length - 20} more.</p>`}</div><div class="acts"><button class="btn pri" data-do="close" autofocus>Done</button></div>`);
};
const halt = () => {
  halted = true;
  const b = $("#dialog [data-do=halt]");
  if (b) { b.ariaDisabled = "true"; b.textContent = "Stopping…"; }
  invoke("stop_clearing", { dialog });
};
const refresh = async (to) => {
  const now = await invoke("start");
  cleared = now.cleared;
  take(now.summary);
  asked = S ? await Promise.all(asked.map(async ([q]) => [q, await answer(q)])) : [];
  await go(to, null, false);
};
// The same place again after a scan. Its numbers are new, so names and paths are used.
const where = () => ({
  view, from, query, name: S?.causes.find((c) => c.id === cause)?.name, ticked: new Set(items.filter((i) => picked.has(i.id)).map((i) => i.path)),
  open: new Set(opened().map(([, path]) => path)), map: mapAt.slice(1).map((r) => r.name), at: $("#main").scrollTop,
});
const opened = (r = top_, path = "") => (!r || !open.has(r.id) ? [] : [[r, path], ...(kids.get(r.id)?.rows ?? []).flatMap((x) => opened(x, `${path}\\${x.name}`))]);
const back = async (was) => {
  // Somewhere else has been opened meanwhile.
  if (view !== (was.view === "review" ? "home" : was.view)) return;
  const id = was.name == null ? null : S.causes.find((c) => c.name === was.name)?.id;
  if (was.view === "review" && id !== undefined) {
    await go("review", id, false);
    picked = new Set(items.filter((i) => i.verdict === 0 && was.ticked.has(i.path)).map((i) => i.id));
    from = was.from;
    say("A new scan has finished, so this list is up to date.", true);
  }
  if (was.view === "folders" && top_) {
    const again = async (r, path) => { for (const x of (await inside(r.id))?.rows ?? []) if (was.open.has(`${path}\\${x.name}`)) { open.add(x.id); await again(x, `${path}\\${x.name}`); } };
    await again(top_, "");
    mapAt = [top_];
    for (const name of was.map) { const next = (await inside(mapAt.at(-1).id))?.rows.find((x) => x.name === name); if (!next?.more) break; mapAt.push(next); }
    await inside(mapAt.at(-1).id);
    // More may have been typed since.
    query = $("#find")?.value || was.query;
    found = query.trim() ? (await ask("find", { text: query })) ?? null : null;
  }
  if (view === "review" || view === "folders") draw();
  $("#main").scrollTop = was.at;
};
$("#dialog").addEventListener("cancel", (e) => { if (busy) { e.preventDefault(); if (busy === "check") halt(); } });
$("#dialog").addEventListener("close", (e) => {
  document.body.append(TOAST);
  // Escape pressed twice closes any dialog, but not while files are being deleted.
  if (busy) return $("#dialog").showModal();
  plan = null;
  keeps = [];
  // Rust keeps a preview, and an update waiting, only while somebody is reading this.
  invoke("close_dialog", { dialog });
  if (again) { again = false; scan(); }
  // The button that opened it may be gone.
  if (document.activeElement === document.body || e.target.contains(document.activeElement)) $("#main").focus({ preventScroll: true });
});

// ---- Folders
const inside = async (id) => {
  if (!kids.has(id)) { const got = await ask("folders", { id }); if (got) kids.set(id, got); }
  return kids.get(id);
};
const ARROW = h`<svg viewBox="0 0 10 10"><path d="M3 1l4 4-4 4"/></svg>`;
// The lines from a folder to what is in it. `more` says for each level whether another row follows there.
const lines = (more, isOpen) => h`${more.map((on, k) => { const end = k === more.length - 1; return (on || end) && h`<i class="ln${end ? " to" : ""}${on ? "" : " end"}" style="left:calc(min(${k * 18}px,28vw) + 9px)"></i>`; })}${isOpen && h`<i class="ln from" style="left:calc(min(${more.length * 18}px,28vw) + 9px)"></i>`}`;
const line = (r, depth, isOpen, more = []) => h`<div class="fr">${((row) => isOpen != null && r.more ? h`<button class="tr" data-folder="${r.id}" title="${r.name}" aria-expanded="${String(isOpen)}">${row}</button>` : h`<div class="tr" title="${r.path ?? r.name}">${row}</div>`)(h`<span class="n" style="padding-left:min(${depth * 18}px,28vw)">${lines(more, isOpen && kids.get(r.id))}<span class="c">${isOpen != null && r.more && ARROW}</span>${r.path ?? r.name}</span>${label(r.verdict)}<span class="gb"><b>${size(r.size)}</b></span><span class="gb mute">${change(r.week)}</span>`)}<button class="btn" data-open="${r.id}" aria-label="Show ${r.name} in File Explorer">Show</button></div>`;
const loose = (bytes, depth, name, more = []) => h`<div class="fr"><div class="tr"><span class="n mute" style="padding-left:calc(min(${depth * 18}px,28vw) + 21px)">${lines(more)}${name}</span><span></span><span class="gb mute">${size(bytes)}</span><span></span></div><span></span></div>`;
const branch = (r, depth, more = []) => {
  const isOpen = open.has(r.id), got = kids.get(r.id);
  const others = got?.rest >= MB;
  return h`${line(r, depth, isOpen, more)}${isOpen && got && h`${got.rows.map((x, i) => branch(x, depth + 1, [...more, others || i < got.rows.length - 1]))}${others && loose(got.rest, depth + 1, "Files and small folders", [...more, false])}`}`;
};
const list = () => {
  const head = h`<div class="fr"><div class="tr h"><span>Folder</span><span>Mostly</span><span class="gb">Size</span><span class="gb">This week</span></div><span></span></div>`;
  if (found) return found.length ? h`${head}${found.map((r) => line(r, 0, null))}${found.length === 200 && h`<p class="mute" style="padding:10px 0">Only the 200 biggest are listed.</p>`}` : h`<p class="mute" style="padding:16px 0">No folder of 1 MB or more has that name.</p>`;
  return h`${head}${top_ && branch(top_, 0)}${S.hidden > GB && loose(S.hidden, 0, "Only visible to an administrator")}`;
};
const folders = () => h`<div class="pad"><h1>Folders</h1><div class="bar"><div class="seg" role="group" aria-label="View"><button data-layout="list" aria-pressed="${String(layout === "list")}">List</button><button data-layout="map" aria-pressed="${String(layout === "map")}">Map</button></div>
${layout === "list" && h`<input type="search" id="find" aria-label="Find a folder" placeholder="Find a folder" value="${query}">`}</div>
<div id="folders">${layout === "list" ? list() : h`<p style="margin-bottom:8px">${mapAt.map((r, i) => i < mapAt.length - 1 ? h`<button class="lnk" data-up="${i}">${r.name}</button> › ` : h`<b>${r.name}</b> <span class="mute">${size(r.size)}</span>`)}</p><div id="map"></div><div class="key">${VERDICT.map((_, v) => label(v))}<span class="sm">The colors show how much of each folder that is. Choose a folder to go in.</span></div>`}</div></div>`;
// Fills a rectangle with pieces that are as square as possible, biggest first.
const squares = (all, x, y, w, hh) => {
  const out = [];
  let rest = all.filter((n) => n.size > 0);
  while (rest.length) {
    const total = sum(rest, (n) => n.size), area = w * hh, short = Math.min(w, hh);
    if (short < 1) break;
    let used = 0, best = Infinity;
    for (let k = 1; k <= rest.length; k++) {
      const row = rest.slice(0, k), thick = ((sum(row, (n) => n.size) / total) * area) / short;
      const worst = Math.max(...[row[0], row[k - 1]].map((n) => { const l = ((n.size / total) * area) / thick; return Math.max(l / thick, thick / l); }));
      if (worst > best) break;
      best = worst; used = k;
    }
    const row = rest.slice(0, used), thick = ((sum(row, (n) => n.size) / total) * area) / short;
    let at = 0;
    for (const n of row) {
      const l = ((n.size / total) * area) / thick;
      out.push(w >= hh ? [n, x, y + at, thick, l] : [n, x + at, y, l, thick]);
      at += l;
    }
    if (w >= hh) { x += thick; w -= thick; } else { y += thick; hh -= thick; }
    rest = rest.slice(used);
  }
  return out;
};
// If one folder fills this one, there is nothing to compare, so go on to that one.
const into = async (r) => {
  const got = await inside(r.id);
  if (!got) return;
  mapAt.push(r);
  if (got.rows[0]?.more && got.rows[0].size > r.size * 0.99) await into(got.rows[0]);
};
const drawMap = () => {
  const box = $("#map"), here = mapAt.at(-1), got = here && kids.get(here.id);
  if (!box || !got) return;
  const pieces = [...got.rows, { name: "Files and small folders", size: got.rest, by: [0, 0, got.rest] }].sort((a, b) => b.size - a.size);
  // A folder is painted with what is in it, so what can go shows from the outside too.
  const paint = ({ size: all, by }) => { let to = 0; return `background:linear-gradient(to right,${by.map((b, v) => { const from = to; to += (b / all) * 100; return b > 0 && `var(--t${v}) ${from}% ${to}%`; }).filter(Boolean).join(",")})`; };
  const inWords = (n) => n.by.map((b, v) => b >= MB && b / n.size >= 0.005 && `${size(b)} ${VERDICT[v]}`).filter(Boolean).join(", ");
  box.innerHTML = h`${squares(pieces, 0, 0, box.clientWidth, box.clientHeight).map(([n, x, y, w, t]) => {
    const tiny = w < 50 || t < 34, place = `left:${x}px;top:${y}px;width:${Math.max(2, w - 2)}px;height:${Math.max(2, t - 2)}px;${paint(n)}`;
    const text = !tiny && h`<b class="v v${n.verdict ?? 2}">${n.name}</b>${t > 52 && h`<span>${size(n.size)}</span>`}`, tip = `${n.name}: ${size(n.size)}${n.verdict == null ? "" : ` (${inWords(n)})`}`;
    return n.more && w > 10 && t > 10 ? h`<button class="tile v${n.verdict}${tiny ? " tiny" : ""}" data-tile="${n.id}" title="${tip}" aria-label="${tip}" style="${place}">${text}</button>`
      : h`<div class="tile v${n.verdict ?? 2}${tiny ? " tiny" : ""}" title="${tip}" style="${place}">${text}</div>`;
  })}`.text;
};

// ---- Limits
const on = (yes) => yes && new Html("checked");
const toggle = (attrs, name, yes, off) => h`<input type="checkbox" role="switch" class="sw" ${new Html(attrs)} aria-label="${name}" ${on(yes)} ${off && new Html("disabled")}>`;
let limited = [], allLimits = false, touched = new Set();
const limitFor = (c) => settings.projects[c.name] ?? { gb: Math.max(5, Math.ceil((c.by[0] / GB) * 1.25 / 5) * 5), on: false };
const passed = () => {
  if (!S) return 0;
  const over = S.causes.filter((c) => settings.projects[c.name]?.on && c.by[0] > settings.projects[c.name].gb * GB).length;
  return over + (settings.free.on && S.free < settings.free.gb * GB ? 1 : 0);
};
// How far it is to a limit: what to say, how full the bar is, and whether it's passed.
const towards = (c, l) => {
  const most = l.gb * GB;
  if (!c) { const low = l.on && S.free < most; return [`${size(S.free)} free now${low ? ", below your limit" : ""}`, most / S.free, low]; }
  const over = l.on && c.by[0] > most;
  return [c.away ? `Not found on ${S.drive}: in the last scan` : `${size(c.by[0])} now${over ? `, ${size(c.by[0] - most)} over` : ""}`, c.by[0] / most, over];
};
const limitRow = (name, [text, share, over], key, limit, says = name) => h`<li class="lim"><div><b>${name}</b><span class="sm${over ? "" : " mute"}">${text}</span></div>
<div class="meter${over ? " over" : ""}"><i style="width:${Math.min(100, share * 100)}%"></i></div>
<label><input type="number" min="1" max="100000" step="1" value="${limit.gb}" data-gb="${key}" aria-label="Limit for ${says}, in GB"> GB</label>${toggle(`data-on="${key}"`, `Tell me about ${says}`, limit.on)}</li>`;
const limits = () => {
  const here = S.causes.filter((c) => c.by[0] >= 100 * MB || settings.projects[c.name]?.on || touched.has(c.name)).sort((a, b) => b.by[0] - a.by[0]);
  const away = Object.keys(settings.projects).filter((n) => can() && (settings.projects[n].on || touched.has(n)) && !S.causes.some((c) => c.name === n));
  const rows = [...here, ...away.map((name) => ({ name, by: [0, 0, 0], away: true }))];
  limited = rows.filter((c, i) => allLimits || i < 12 || settings.projects[c.name]?.on || touched.has(c.name));
  const some = Object.values(settings.projects).some((l) => l.on), any = settings.free.on || some;
  return h`<div class="pad"><h1>Limits</h1><p class="mute lede">DiskPier tells you when a limit is passed. It never clears anything by itself.${drives.length > 1 && ` It watches the drive chosen beside Scan again, which is ${S.drive}: now.`}</p>
${any && !settings.tray && h`<div class="box note"><p>Close this window and DiskPier ends, so it can't tell you anything. It can stay as a small icon beside the clock instead.</p><button class="btn pri" data-do="tray">Stay by the clock</button></div>`}
${some && settings.tray && !settings.dailyScan && h`<div class="box note"><p>Project sizes are only known after a scan. Scan once a day to hear about them while this window is closed.</p><button class="btn pri" data-do="daily">Scan once a day</button></div>`}
<h2 class="part">Tell me when free space drops below</h2><ul class="list">${limitRow(`Free space on ${S.drive}:`, towards(null, settings.free), "free", settings.free)}</ul>
<h2 class="part">Tell me when a project's rebuildable files pass</h2><ul class="list">${limited.map((c, i) => {
    const l = limitFor(c);
    return limitRow(c.name, towards(c, l), i, l);
  })}</ul>${limited.length < rows.length && h`<button class="lnk" data-do="limits" data-after="${limited.length}">Show ${rows.length - limited.length} more</button>`}
${!rows.length && h`<p class="mute" style="padding:12px 0">No project has 100 MB or more that can be rebuilt.</p>`}</div>`;
};
const setLimit = (key, change) => {
  if (key === "free") Object.assign(settings.free, change);
  else { const c = limited[+key]; touched.add(c.name); settings.projects[c.name] = { ...limitFor(c), ...change }; }
  save();
};
const limitOf = (key) => (key === "free" ? settings.free : limitFor(limited[+key]));
// Only the numbers around the box change, so a click or Tab that left it still lands.
const typedLimit = (box) => {
  const key = box.dataset.gb, gb = Math.round(+box.value);
  if (gb >= 1) setLimit(key, { gb: Math.min(100000, gb) });
  box.value = limitOf(key).gb;
  const [text, share, over] = towards(key === "free" ? null : limited[+key], limitOf(key)), row = box.closest("li");
  const says = row.querySelector("span"), bar = row.querySelector(".meter");
  says.textContent = text;
  says.classList.toggle("mute", !over);
  bar.classList.toggle("over", over);
  bar.firstChild.style.width = Math.min(100, share * 100) + "%";
  badge();
};

// ---- Ask. The answers come from the last scan, by plain rules.
let asked = [];
const IDEAS = ["What grew this week?", "What can I clear?", "When will my drive be full?", "What did Codex make?", "What can't you see?"];
const table = (rows) => h`<div class="ans">${rows.map(([name, a, b]) => h`<span title="${name}">${name}</span><span class="gb">${a}</span><span>${b}</span>`)}</div>`;
const LOOK = () => (can() ? "Review" : "See the list");
const see = (id, text = LOOK()) => h`<button class="btn" data-review="${id}">${text}</button>`;
const places = async (thing, path) => {
  let got = thing ? await invoke("find", { at: S.at, text: thing }) : [];
  if (path && got.some((r) => r.path.toLowerCase() === path)) got = got.filter((r) => r.path.toLowerCase() === path);
  if (!got.length) return h`<p>${thing ? `No project or folder of 1 MB or more is called “${thing}”.` : "Name a project or a folder, and I can look it up."}</p>`;
  if (path && got.length === 1) return h`<p>The label says what most of this folder is. The Folders page shows what is inside.</p>${table([[got[0].path, size(got[0].size), label(got[0].verdict)]])}`;
  return h`<p>${got.length === 200 ? "At least 200 folders have" : count(got.length, "folder has", "folders have")} “${thing}” in the name. The label says what most of each one is.</p>${table(got.slice(0, 6).map((r) => [r.path, size(r.size), label(r.verdict)]))}`;
};
const seeAll = (named) => (named.length === 1 ? see(named[0].id) : h`<div class="ideas">${named.map((c) => see(c.id, `${LOOK()}: ${c.name}`))}</div>`);
// What can go from one project, in words.
const parts = (c) => `${c.by[0] < MB ? "Nothing in it is known to be rebuildable." : can() ? `${size(c.by[0])} of it can be rebuilt, and DiskPier can clear that part.` : `${size(c.by[0])} of it can be rebuilt. DiskPier only clears folders ${ONLY()}.`}${c.by[1] >= MB ? ` ${size(c.by[1])} is your call.` : ""}${c.by[2] < MB ? "" : c.by[0] + c.by[1] < MB ? " Keep all of it." : ` Keep the other ${size(c.by[2])}.`}`;
const ANSWERS = {
  full: () => { const left = full(); return h`<p>${left == null ? `At this week's pace, ${S.drive}: isn't filling up.` : `At this week's pace, ${S.drive}: is full in ${left > 365 ? "over a year" : "about " + fullIn(left)}.`} It has ${size(S.free)} free.${isOld() && ` That was so ${when(S.at)}, when it was last scanned.`}</p>`; },
  free: () => h`<p>${S.drive}: has ${size(S.free)} free of ${size(S.total)}.</p>`,
  grew: ({ named, period, days: n, other }) => {
    const p = n ? OWN : S.periods[period] ? period : 2, by = (c) => grown(c, p, n), then = during(p, n), guess = (measured(p, n) ? "" : " This is estimated from file dates.") + (other ? ` I can look at today, this week, the time since your last scan, or a number of days up to ${DAYS}.` : "");
    if (named.length) return h`${named.map((c) => h`<p><b>${c.name}</b> ${by(c) <= -MB ? `shrank by ${size(by(c))}` : by(c) >= MB ? `grew by ${size(by(c))}` : "didn't change much"} ${then}. It is ${size(c.size)} now, of which ${size(c.by[0])} can be rebuilt.</p>`)}${guess && h`<p>${guess}</p>`}${seeAll(named)}`;
    const most = S.causes.filter((c) => by(c) >= 50 * MB).sort((a, b) => by(b) - by(a)).slice(0, 5);
    return most.length ? h`<p>These grew the most ${then}.${guess}</p>${table(most.map((c) => [c.name, change(by(c)), label(mostly(c.by))]))}${see(most[0].id, `Look at ${most[0].name}`)}` : h`<p>Nothing grew by more than 50 MB ${then}.${guess}</p>`;
  },
  shrank: ({ period, days: n }) => {
    const p = n ? OWN : S.periods[period] ? period : 2, by = (c) => grown(c, p, n), then = during(p, n), less = S.causes.filter((c) => by(c) <= -50 * MB).sort((a, b) => by(a) - by(b)).slice(0, 5);
    return less.length ? h`<p>These shrank the most ${then}.</p>${table(less.map((c) => [c.name, change(by(c)), label(mostly(c.by))]))}` : h`<p>Nothing is known to have shrunk by more than 50 MB ${then}.${!measured(p, n) && " I can only tell once there are older scans to compare with."}</p>`;
  },
  clear: () => S.ready ? h`<p>${size(S.ready)} can be rebuilt${can() ? ", so it can be cleared" : `. DiskPier only clears folders ${ONLY()}`}. These are the biggest.</p>${table(names(S.top).map((n, k) => [n, size(S.top[k].size), label(0)]))}${see("all")}` : h`<p>Nothing that DiskPier knows can be rebuilt is left on ${S.drive}:.</p>`,
  safe: ({ named, thing, path }) => named.length ? h`${named.map((c) => h`<p><b>${c.name}</b> is ${size(c.size)}. ${parts(c)}</p>`)}${seeAll(named)}` : places(thing, path),
  size: ({ named, thing, path }) => named.length ? h`${named.map((c) => h`<p><b>${c.name}</b> takes ${size(c.size)}, and ${size(c.by[0])} of that can be rebuilt.</p>`)}${seeAll(named)}` : places(thing, path),
  biggest: () => h`<p>These take the most space on ${S.drive}:.</p>${table([...S.causes].sort((a, b) => b.size - a.size).slice(0, 6).map((c) => [c.name, size(c.size), label(mostly(c.by))]))}`,
  busiest: () => { const d = S.day.slice(0, 30), at = d.indexOf(Math.max(...d)); return h`<p>In the last 30 days, the most was added ${at ? `on ${day(at, { weekday: "long", month: "long", day: "numeric" })}` : "today"}: ${size(d[at])}. Only files that are still there count.</p>`; },
  hidden: () => h`<p>${S.hidden > GB ? `${size(S.hidden)} on ${S.drive}: is only visible to an administrator, such as restore points and other people's files.` : `DiskPier could account for nearly all of ${S.drive}:.`}${S.refused > 0 && ` Windows refused to show ${count(S.refused, "folder", "folders")}.`}</p>`,
  cleared: () => cleared.length ? h`<p>You have cleared ${size(sum(cleared, (c) => c.bytes))} with DiskPier.</p>${table(cleared.slice(0, 6).map((c) => [when(c.at), size(c.bytes), folderCount(c.places)]))}` : h`<p>You haven't cleared anything with DiskPier yet.</p>`,
  agent: async ({ agent }) => {
    const asked = agent ? [agent] : ["Claude Code", "Codex", "Cursor", "Grok Build"];
    const found = await Promise.all(asked.map((a) => invoke("made_by", { at: S.at, agent: a })));
    const who = asked.filter((_, n) => agent || found[n].length), got = found.filter((g) => agent || g.length);
    if (!who.length) return h`<p>Nothing on ${S.drive}: is known to be made with a coding agent.</p>`;
    const top = got.map((g) => g.sort((x, y) => y.size - x.size).slice(0, 6));
    return h`${who.map((a, n) => got[n].length ? h`<p>${size(sum(got[n], (i) => i.size))} is known to be made with ${a}. ${got[n].every((i) => i.verdict === 0) ? "All" : size(sum(got[n].filter((i) => i.verdict === 0), (i) => i.size))} of it can be rebuilt.</p>${table(names(top[n]).map((name, k) => [name, size(top[n][k].size), label(top[n][k].verdict)]))}` : h`<p>Nothing on ${S.drive}: is known to be made with ${a}.</p>`)}`;
  },
  scan: () => h`<p>The last scan of ${S.drive}: was ${when(S.at)}. It read ${count(S.files, "file", "files")} in ${count(S.folders, "folder", "folders")} and took ${count(Math.round(S.seconds), "second", "seconds")}.</p>`,
  labels: () => h`<p>Every folder has one of three labels. <b>Why?</b> in a project shows the reasons.</p><p>${label(0)}<br>A tool made it, and that tool can make or download it again. Only these can be cleared.</p><p>${label(1)}<br>It may be replaceable, but only you know if you still need it.</p><p>${label(2)}<br>Your own files, programs, chats, and everything DiskPier doesn't know.</p>`,
  help: () => h`<p>I can answer questions about sizes, growth, what can be cleared, and what I can't see. The name of a project or a folder works too, such as “${S.causes[0]?.name ?? "target"}”.</p>`,
  limits: () => h`<p>On the <b>Limits</b> page, you choose when DiskPier tells you about low free space or a project that grows too big. It never clears anything by itself.</p><button class="btn" data-view="limits">Open Limits</button>`,
  clearing: () => h`<p>DiskPier only clears what a tool made and can make or download again. Your own code, notes and other files stay where they are, even inside those folders, and the preview lists them first.</p><p>Clearing can't be undone. You choose folders, see the preview, and then they are deleted for good. They don't go to the Recycle Bin, because the space would stay in use.</p><p>What was cleared comes back when you build or install again, so the next build is slower.</p>`,
  unknown: () => h`<p>I can't answer that one. I know about sizes, growth, what can be cleared, and what I can't see. The name of a project or a folder works too, such as “${S.causes[0]?.name ?? "target"}”.</p>`,
};
const answer = async (text) => {
  const got = Ask.understand(text, S.causes.map((c) => c.name));
  try { return await ANSWERS[got.kind]({ ...got, named: S.causes.filter((c) => got.names.includes(c.name)).slice(0, 5) }); } catch (e) { return h`<p>${String(e)}</p>`; }
};
const answered = ([q, a]) => h`<section class="box"><h2>${q}</h2>${a}</section>`;
const reply = async (text) => {
  if (!S || !Ask.understand(text, [])) return;
  asked = [[text.trim().slice(0, 300), await answer(text)], ...asked].slice(0, 20);
  // Only the new one is added, so a screen reader reads that and nothing else.
  const list = $("#answers");
  if (!list) return;
  list.insertAdjacentHTML("afterbegin", answered(asked[0]).text);
  while (list.children.length > 20) list.lastElementChild.remove();
  $("#question").value = "";
  $("#main").scrollTop = 0;
};
const askPage = () => h`<div class="pad"><h1>Ask about your disk</h1><p class="mute lede">Fixed rules answer from your last scan. No AI is used, and nothing leaves this PC.</p>
<form class="bar" id="ask"><input type="text" id="question" maxlength="300" autocomplete="off" aria-label="Your question" placeholder="For example, how big is ${S.causes[0]?.name ?? "target"}?"><button class="btn pri">Ask</button></form>
<div class="ideas">${IDEAS.map((q) => h`<button class="btn" data-idea="${q}">${q}</button>`)}</div>
<div id="answers" role="log" aria-live="polite">${asked.map(answered)}</div></div>`;

// ---- Settings, and the page before the first scan
const choices = h`<div class="seg" role="group" aria-label="Theme">${["auto", "light", "dark"].map((t) => h`<button data-theme-is="${t}">${t[0].toUpperCase() + t.slice(1)}</button>`)}</div>`;
const settingsPage = () => h`<div class="pad"><h1>Settings</h1>
<div class="set" style="margin-top:16px"><b>Theme</b>${choices}</div>
<div class="set"><div><b>Scan when</b><br><span class="mute sm">Scans only read. They never change your files.</span></div><select id="when" aria-label="Scan when"><option value="open">I open DiskPier</option><option value="click" ${!settings.scanOnOpen && new Html("selected")}>I choose Scan</option></select></div>
<div class="set"><div><b>Stay by the clock</b><br><span class="mute sm">Closing the window leaves a small icon beside the clock that watches your limits.</span></div>${toggle('data-set="tray"', "Stay by the clock", settings.tray)}</div>
<div class="set sub"><div><b>Scan once a day</b><br><span class="mute sm">Only while the window is closed, and never on battery.${!settings.tray && " Needs Stay by the clock."}</span></div>${toggle('data-set="dailyScan"', "Scan once a day", settings.tray && settings.dailyScan, !settings.tray)}</div>
<div class="set sub"><div><b>Start with Windows</b><br><span class="mute sm">Starts with just the icon, without a window.${!settings.tray && " Needs Stay by the clock."}</span></div>${toggle('data-set="startup"', "Start with Windows", startup, !settings.tray)}</div>
<div class="set"><div><b>Look for updates</b><br><span class="mute sm">Asks GitHub when you open DiskPier, at most once a day, or after an hour if that failed. Nothing is installed until you choose Update.${!updates && " This build has no update key, so it can't update itself."}</span></div>${toggle('data-set="updates"', "Look for updates", updates && settings.updates, !updates)}</div>
<div class="set"><div><b>Clearing history</b><br><span class="mute sm">${cleared.length ? h`${size(sum(cleared, (c) => c.bytes))} in all.${cleared.slice(0, 5).map((c) => h`<br>${size(c.bytes)} from ${folderCount(c.places)}, ${when(c.at)}`)}` : "Nothing cleared yet."}</span></div></div>
<div class="set"><div><b>Privacy</b><br><span class="mute sm">No account and no tracking. Your folder list stays on this PC. DiskPier itself only goes online to look for updates.</span></div></div>
${S && h`<div class="set"><div><b>Last scan</b><br><span class="mute sm">${count(S.files, "file", "files")} in ${count(S.folders, "folder", "folders")}, ${when(S.at)}. It took ${count(Math.round(S.seconds), "second", "seconds")}${S.reading > 0 && `, ${Math.round(S.reading)} of them to read the folders`}.${S.refused > 0 && ` Windows refused to show ${count(S.refused, "folder", "folders")}.`}</span></div></div>`}
<div class="set"><div><b>DiskPier ${version}</b><br><span class="mute sm">Free and open source.</span></div><div class="two"><button class="btn" data-do="look" ${!updates && new Html("disabled")}>Check for updates</button><button class="btn" data-do="project">Open the project page</button></div></div></div>`;
const empty = () => h`<div class="empty"><h1>See what filled ${drive}:</h1><p>DiskPier reads folder names, sizes and dates. A scan never changes your files. The first one can take a minute or two.</p>
<div id="first">${firstScan()}</div></div>`;
const firstScan = () => scanning ? h`${meter()}<p data-progress>${progress()}</p>${halting()}` : h`<button class="btn pri" data-do="scan">Scan ${drive}:</button>`;

// ---- Updates
const drawUpdate = (got) => {
  offered = Update.newest(offered, got);
  const box = $("#update"), now = Update.banner(offered, version);
  const text = now ? h`<p>${now.strong && h`<b>${now.strong}</b> `}${now.text}</p>${now.buttons.map(([what, name, main]) => h`<button class="btn${main ? " pri" : ""}" data-do="${what}">${name}</button>`)}`.text : "";
  // While only the percentage changes, a click on a button must not get lost.
  const p = box.querySelector("p"), had = [...box.querySelectorAll("button")].map((b) => b.dataset.do).join();
  if (now && p && !now.strong && had === now.buttons.map(([what]) => what).join()) { p.textContent = now.text; return; }
  const on = box.contains(document.activeElement);
  box.innerHTML = text;
  if (on) (box.querySelector(".pri") ?? box.querySelector("button") ?? $("#main")).focus({ preventScroll: true });
};
const look = async (asked) => {
  try {
    const { ended, update } = await invoke("look_for_update", { asked });
    drawUpdate(update);
    const text = Update.answer(ended, asked, version);
    if (text) say(text, true);
  } catch (e) { if (asked) say(String(e)); }
};
const update = async () => {
  const offer = offered?.offer?.id;
  if (offer == null) return;
  const progress = new Channel();
  progress.onmessage = drawUpdate;
  // DiskPier ends while this waits, unless something goes wrong.
  try {
    const { problem, update } = await invoke("install_update", { window: page, offer, progress });
    drawUpdate(update);
    say(problem);
  } catch (e) { say(String(e)); }
};

// ---- Scanning
const progress = () => scanning.stopping ? "Stopping…" : scanning.labels ? "Checking what can be rebuilt…" : `Reading folders: ${scanning.folders.toLocaleString("en-US")}`;
const share = () => (S && !scanning.labels ? `width:${Math.min(95, (scanning.folders / S.folders) * 95)}%` : "");
const meter = () => h`<div class="meter${share() ? "" : " wait"}"><i style="${share()}"></i></div>`;
const halting = () => h`<button class="btn" data-do="stop" ${scanning.stopping && new Html('aria-disabled="true"')}>Stop</button>`;
let drawn = "";
const drawScan = () => {
  const box = $("#scan"), first = $("#first"), now = document.activeElement;
  // While it only counts on, the button has to stay the same one, or a click on it is lost.
  const state = JSON.stringify([!!scanning, scanning?.labels, scanning?.stopping, S?.at, drive, drives, !!first]);
  if (state === drawn && scanning) {
    document.querySelectorAll("[data-progress]").forEach((e) => { e.textContent = progress(); });
    document.querySelectorAll("#scan .meter i, #first .meter i").forEach((e) => { e.style = share(); });
    return;
  }
  drawn = state;
  const had = box.contains(now) && (now.id ? "#drive" : ".btn"), was = first?.contains(now);
  const pick = drives.length > 1 && h`<select id="drive" aria-label="Drive" ${scanning && new Html("disabled")}>${drives.map((d) => h`<option ${d === drive && new Html("selected")}>${d}:</option>`)}</select>`;
  box.innerHTML = part(scanning && (S || !first) ? h`<span data-progress>${progress()}</span>${meter()}${pick}${halting()}` : !S ? pick : h`<span>Scanned ${when(S.at)}</span>${pick}<button class="btn" data-do="scan">Scan again</button>`);
  if (had) (box.querySelector(`${had}:enabled`) ?? box.querySelector("button"))?.focus();
  if (first) {
    first.innerHTML = firstScan().text;
    if (was) first.querySelector("button")?.focus();
  }
};
const take = (summary) => {
  S = summary;
  if (!S) return;
  S.day = Array.from({ length: DAYS }, (_, ago) => sum(S.causes, (c) => inDays(ago, c)));
  S.colour = colours();
  if (period !== OWN && !S.periods[period]) period = 2;
  // Numbers from the scan before mean nothing now.
  one = null; items = []; picked.clear(); why.clear(); kids.clear(); open = new Set([0]); top_ = null; mapAt = []; found = null; query = ""; cause = null;
  if (view === "review") view = "home";
};
const scan = () => { if (!scanning) scanRun = runScan(); return scanRun; };
const stopScan = () => { if (!scanning) return; scanning.stopping = true; drawScan(); invoke("stop"); };
const runScan = async () => {
  scanning = { folders: 0, labels: false, since: Date.now() };
  drawScan();
  const news = new Channel();
  news.onmessage = (n) => {
    if (!scanning) return;
    if (n == null) scanning.labels = true; else scanning.folders = n;
    drawScan();
  };
  let done = false;
  try { done = await invoke("scan", { progress: news }); } catch (e) { say(String(e)); }
  scanning = null;
  try {
    if (done) {
      // Read just before it is replaced, because people go on using the window.
      const was = where();
      await refresh(view === "review" ? "home" : view);
      await back(was);
    }
  } catch (e) { say(String(e)); }
  // Whatever happened, the header has to say that the scan is over.
  drawScan();
};

// ---- Drawing and moving around
const PAGES = { home, review, folders, limits, ask: askPage, settings: settingsPage };
const TABS = [["home", "What grew"], ["folders", "Folders"], ["limits", "Limits"], ["ask", "Ask"], ["settings", "Settings"]];
const badge = () => { const n = passed(), b = $("#nav .badge"); b.hidden = !n; b.textContent = n; b.ariaLabel = `${n} passed`; };
// What the keyboard is on, and what is typed there, so a redraw doesn't take it away.
const held = () => {
  const e = document.activeElement, typed = $("#question")?.value;
  const rest = () => { if (typed && $("#question")) $("#question").value = typed; };
  if (e === $("#main") || !$("#main").contains(e)) return rest;
  if (e.dataset.gb) {
    const key = e.dataset.gb, name = key === "free" ? null : limited[+key].name, text = e.value;
    // Saves it now. Otherwise, the browser would do that halfway through the redraw.
    e.blur();
    return () => {
      const box = $(`[data-gb="${name == null ? "free" : limited.findIndex((c) => c.name === name)}"]`);
      if (!box) return;
      box.focus({ preventScroll: true });
      // Setting it anew puts the cursor at the end.
      box.value = ""; box.value = text;
    };
  }
  if (e.id === "days") {
    const text = e.value;
    return () => { const box = $("#days"); if (!box) return; box.focus({ preventScroll: true }); box.value = ""; box.value = text; };
  }
  const kind = ["set", "on", "period", "chart", "layout", "themeIs", "do"].find((k) => k in e.dataset);
  const same = e.id && !e.dataset.pick ? `#${e.id}` : kind && `[data-${kind.replace("I", "-i")}="${e.dataset[kind]}"]`;
  const place = e.type === "text" || e.type === "search" ? [e.value, e.selectionStart, e.selectionEnd] : null;
  return () => {
    rest();
    const now = same && $("#main").querySelector(same);
    now?.focus({ preventScroll: true });
    if (now && place) { now.value = place[0]; now.setSelectionRange(place[1], place[2]); }
  };
};
const draw = (focus) => {
  const again = held(), main = $("#main"), at = main.scrollTop;
  $("#tip").hidden = true;
  $("#nav").innerHTML = h`${TABS.map(([k, t]) => h`<button data-view="${k}" ${(view === "review" ? from : view) === k && new Html('aria-current="page"')}>${t}${k === "limits" && h` <span class="badge"></span>`}</button>`)}`.text;
  badge();
  main.innerHTML = (S || view === "settings" ? PAGES[view]() : empty()).text;
  document.querySelectorAll("[data-theme-is]").forEach((b) => b.setAttribute("aria-pressed", settings.theme === b.dataset.themeIs));
  main.scrollTop = at;
  drawMap();
  if (focus) ($(focus) ?? main).focus({ preventScroll: true }); else again();
  // On the first scan, the header shows it on the pages that don't.
  if (scanning) drawScan();
};
// Going into a folder in the map. The last one has nothing to go into, but a way back.
const drawInside = () => { draw(); ($(".tile[data-tile]") ?? [...document.querySelectorAll("[data-up]")].at(-1) ?? $("#main")).focus({ preventScroll: true }); };
const go = async (to, which = null, focus = true) => {
  if (to !== view) touched.clear();
  if (to === "review" && view !== "review") from = view;
  view = to;
  if (to !== "review") one = null;
  if (to === "review") {
    cause = which;
    items = (await ask("review", { cause })) ?? [];
    picked = new Set();
    why.clear();
  }
  if (to === "folders" && S) {
    top_ ??= await ask("folders", { id: null });
    if (top_) { await inside(0); if (!mapAt.length) mapAt = [top_]; }
  }
  draw();
  $("#main").scrollTop = 0;
  if (focus) $("#main").focus({ preventScroll: true });
};
// The icon by the clock and notifications can ask for a page. Not during a clearing.
const visit = (to) => { if (!busy && !$("#dialog").open) go(to); };
const choose = async (letter) => {
  try { await invoke("choose_drive", { drive: letter }); } catch (e) { say(String(e)); return drawScan(); }
  asked = [];
  drive = letter;
  await refresh("home");
  drawScan();
  $("#drive")?.focus();
};
const flip = async (name, yes) => {
  if (name === "startup") {
    try { await invoke("start_with_windows", { on: yes }); startup = yes; } catch (e) { say(String(e)); }
  } else {
    settings[name] = yes;
    if ((await save()) && name === "tray" && !yes) startup = false;
  }
  draw(`[data-set="${name}"]`);
};
let saved;
const use = (text) => {
  saved = text;
  settings = JSON.parse(text);
  // Without a prototype, a project called "constructor" is only a name.
  settings.projects = Object.assign(Object.create(null), settings.projects);
};
const save = async () => {
  const text = JSON.stringify(settings);
  try { await invoke("save_settings", { settings }); saved = text; return true; } catch (e) {
    // The page goes back to what still counts.
    use(saved); theme(); draw(); say(String(e));
    return false;
  }
};

document.addEventListener("click", async (e) => {
  const mark = e.target.closest("[data-days] [data-ago]");
  if (mark) { $("#tip").hidden = true; return chooseDay(+mark.dataset.ago); }
  const b = e.target.closest("button");
  if (!b || b.disabled || b.ariaDisabled === "true") return;
  const d = b.dataset;
  if (d.view) go(d.view);
  else if (d.review) go("review", d.review === "all" ? null : +d.review);
  else if (d.period) {
    period = settings.period = +d.period; all = false; one = null;
    draw(period === OWN ? "#days" : `[data-period="${d.period}"]`);
    if (period === OWN) $("#days").select();
    save();
  }
  else if (d.chart) { chart = d.chart; draw(`[data-chart="${d.chart}"]`); }
  else if (d.why) { const id = +d.why; why.has(id) ? why.delete(id) : why.add(id); draw(`[data-why="${id}"]`); }
  else if (d.show) ask("show", { item: +d.show });
  else if (d.lost) ask("show", { lost: +d.lost });
  else if (d.job) ask("show", { job: +d.job });
  else if (d.open) ask("show", { folder: +d.open });
  else if (d.layout) { layout = d.layout; found = null; query = ""; draw(`[data-layout="${d.layout}"]`); }
  else if (d.folder && !found) { const id = +d.folder; if (open.has(id)) open.delete(id); else if (await inside(id)) open.add(id); draw(`[data-folder="${id}"]`); }
  else if (d.tile) { const r = kids.get(mapAt.at(-1).id).rows.find((x) => x.id === +d.tile); await into(r); drawInside(); }
  else if (d.up) { mapAt.length = +d.up + 1; drawInside(); }
  else if (d.themeIs) { settings.theme = d.themeIs; theme(); draw(`[data-theme-is="${d.themeIs}"]`); save(); }
  else if (d.idea) reply(d.idea);
  else if (d.do === "tray") { settings.tray = true; await save(); draw("#main"); }
  else if (d.do === "daily") { settings.dailyScan = true; await save(); draw("#main"); }
  else if (d.do === "limits") { allLimits = true; draw(`[data-gb="${d.after}"]`); }
  else if (d.do === "project") ask("project_page", { page: "project" });
  else if (d.do === "wrong") ask("project_page", { page: "label" });
  else if (d.do === "news") ask("project_page", { page: "news" });
  else if (d.do === "look") { b.ariaDisabled = "true"; await look(true); b.ariaDisabled = null; }
  else if (d.do === "update") update();
  else if (d.do === "later") { const got = await ask("put_off_update", { offer: offered.offer.id }); if (got) drawUpdate(got); }
  else if (d.do === "stop-update") { const got = await ask("cancel_update", { window: page }); if (got) drawUpdate(got); }
  else if (d.do === "scan") scan();
  // The second click of a double-click on Scan again lands on this button.
  else if (d.do === "stop") { if (Date.now() - scanning?.since > 500) stopScan(); }
  else if (d.do === "period") { one = null; all = false; draw("[data-days]"); }
  else if (d.do === "all") { all = true; draw(); document.querySelectorAll("button.rw")[+d.after]?.focus(); }
  else if (d.do === "preview") preview();
  else if (d.do === "clear") clear();
  else if (d.do === "halt") halt();
  else if (d.do === "settle") { if (!(await settleUp())) $("#dialog").close(); }
  else if (d.settle) settle(d.settle === "undo");
  else if (d.do === "close") $("#dialog").close();
  else if (d.do === "hush") TOAST.hidden = true;
});
document.addEventListener("change", (e) => {
  const t = e.target;
  if (t.dataset.pick) { const id = +t.dataset.pick; t.checked ? picked.add(id) : picked.delete(id); draw(`[data-pick="${id}"]`); }
  else if ("doAll" in t.dataset) { picked = new Set(t.checked ? items.filter((i) => i.verdict === 0).map((i) => i.id) : []); draw("[data-do-all]"); }
  else if (t.dataset.set) flip(t.dataset.set, t.checked);
  else if (t.dataset.on) { setLimit(t.dataset.on, { on: t.checked }); draw(`[data-on="${t.dataset.on}"]`); }
  else if (t.dataset.gb) typedLimit(t);
  else if (t.id === "drive") choose(t.value[0]);
  else if (t.id === "when") { settings.scanOnOpen = t.value === "open"; save(); }
});
// A long list is only put together when somebody wants to see it.
document.addEventListener("toggle", (e) => {
  const all = e.target.matches?.("[data-kept]") && e.target.querySelector(".all");
  if (!all || all.textContent) return;
  const o = keeps[[...document.querySelectorAll("#dialog .group:has([data-kept])")].indexOf(e.target.closest(".group"))];
  all.textContent = o.kept.map(([name, bytes]) => (bytes < MB ? name : `${name}, ${size(bytes)}`)).join("\n");
}, true);
document.addEventListener("submit", (e) => { e.preventDefault(); if (e.target.id === "ask") reply($("#question").value); });
let typing;
document.addEventListener("input", (e) => {
  if (e.target.id === "days") {
    const n = +e.target.value;
    if (Number.isInteger(n) && n >= 2 && n <= DAYS && n !== settings.days) { settings.days = n; draw(); save(); }
    return;
  }
  if (e.target.id !== "find") return;
  query = e.target.value;
  clearTimeout(typing);
  typing = setTimeout(async () => {
    const text = query, got = text.trim() ? await ask("find", { text }) : null;
    // Something newer may have been typed meanwhile. The box itself isn't redrawn.
    if (text !== query || !$("#find")) return;
    found = got ?? null;
    $("#folders").innerHTML = list().text;
  }, 150);
});
const tip = (mark, x, y) => {
  const p = $("#tip");
  p.textContent = tipFor(+mark.dataset.ago);
  p.hidden = false;
  p.style.left = Math.min(innerWidth - p.offsetWidth - 8, Math.max(8, x + 14)) + "px";
  p.style.top = (y + p.offsetHeight + 24 > innerHeight ? y - p.offsetHeight - 12 : y + 16) + "px";
};
document.addEventListener("pointermove", (e) => {
  const mark = e.target.closest?.("[data-ago]");
  if (mark) tip(mark, e.clientX, e.clientY); else $("#tip").hidden = true;
});
// The list of folders, like the one in File Explorer.
document.addEventListener("keydown", (e) => {
  const row = e.target.closest?.("button.tr[data-folder]"), isOpen = row?.ariaExpanded === "true";
  if (!row || e.ctrlKey || e.altKey || e.shiftKey) return;
  const rows = [...document.querySelectorAll("button.tr[data-folder]")], next = { ArrowDown: 1, ArrowUp: -1 }[e.key];
  if (next) rows[rows.indexOf(row) + next]?.focus();
  else if ((e.key === "ArrowRight" && !isOpen) || (e.key === "ArrowLeft" && isOpen)) row.click();
  else return;
  e.preventDefault();
});
// The charts can be read with the arrow keys too.
document.addEventListener("keydown", (e) => {
  const box = e.target, days = +box.dataset?.days;
  if (!days) return;
  if (e.key === "Enter" || e.key === " ") { const at = box.querySelector(".at"); if (at) { e.preventDefault(); chooseDay(+at.dataset.ago); } return; }
  const week = days > 30 ? 7 : 1;
  const step = { ArrowLeft: week, ArrowRight: -week, ArrowUp: 1, ArrowDown: -1 }[e.key];
  if (!step) return;
  e.preventDefault();
  const was = box.querySelector(".at"), ago = was ? Math.min(days - 1, Math.max(0, +was.dataset.ago + step)) : 0;
  was?.classList.remove("at");
  const mark = box.querySelector(`[data-ago="${ago}"]`), r = mark.getBoundingClientRect();
  mark.classList.add("at");
  tip(mark, r.right, r.top);
});
document.addEventListener("focusout", (e) => {
  if (e.target.id === "days") e.target.value = settings.days;
  if (e.target.dataset?.gb) e.target.value = limitOf(e.target.dataset.gb).gb;
  if (!e.target.dataset?.days) return;
  e.target.querySelector(".at")?.classList.remove("at");
  $("#tip").hidden = true;
});
const theme = () => { if (settings.theme === "auto") delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = settings.theme; };
new ResizeObserver(drawMap).observe($("#main"));

(async () => {
  let start;
  try { start = await invoke("start"); } catch (e) {
    $("#main").innerHTML = h`<div class="empty"><h1>DiskPier couldn't start</h1><p class="path">${String(e)}</p></div>`.text;
    return;
  }
  ({ drive, drives, clears, startup, practice, version, cleared, updates, window: page } = start);
  use(JSON.stringify(start.settings));
  period = settings.period;
  $("#practice").hidden = !practice;
  theme();
  take(start.summary);
  if (start.first) await go(start.first); else draw();
  drawScan();
  drawUpdate(start.update);
  look(false);
  // A clearing left half done comes first. The scan then follows it.
  const wanted = settings.scanOnOpen && S;
  if (await settleUp()) again = wanted; else if (wanted) scan();
})();

"use strict";
// Works out what a typed question is about. Plain word rules, on this PC only.
const Ask = (() => {
  const plain = (text) => text.toLowerCase().replace(/[’‘]/g, "'").replace(/[^\p{L}\p{N}_.\-' ]+/gu, " ").replace(/[.'-]+(?= |$)/g, "").replace(/\s+/g, " ").trim();
  // "weather app" means weather-app too.
  const spaced = (text) => text.replace(/[-_ ]+/g, " ");
  const words = (list) => new Set(list.split(" "));
  // Words of the rules below. A project called "safe" is only meant when it's all there is.
  const KEYS = words("safe build builds built big bigger biggest clear clean delete remove free full keep new most grew grow size space left made make largest last today week scan");
  const COMMON = new Set([...KEYS, ...words("a about all am an and any app apps are at ate be been between but by can can't cleaned cleared claude codex could data day days deleted did disk do does drive "
    + "each eat eating else explain file files fill filled filling fills find folder folders for from gb get gets getting go gone got growing grown had has have hello hey how huge i if in into is it its just know "
    + "large larger leave list lot many may me mean means more much my need no not now of off ok okay on or our out over please pc project projects really rebuild rebuildable rebuilt removed right room run runs safely scanned "
    + "see should show since so some still storage take takes taking tell than that the their them there these they thing things this to too up us use used uses using was went were what what's when where which who why will with "
    + "work works would yesterday yet you your computer happened go")]);
  // The end of a name such as "app (in Documents)" is only there to tell two apart.
  const short = (name) => spaced(plain(name.replace(/ \(in .*\)$/, "")));
  const holds = (text, part) => part && ` ${text} `.includes(` ${part} `);
  const pointed = (text, word) => text === word || new RegExp(`(^| )(is|delete|clear|remove|did|does|project|called|of|in|about)( the project)? ${word}( |$)`).test(text);

  // Which projects are meant. A full name wins over a part of one.
  const named = (text, names) => {
    const meant = (own) => holds(text, own) && (!COMMON.has(own) || (KEYS.has(own) ? text === own : pointed(text, own)));
    let whole = names.filter((n) => meant(short(n)));
    if (whole.length) {
      whole = whole.filter((n) => !whole.some((m) => short(m) !== short(n) && holds(short(m), short(n))));
      return whole;
    }
    const said = text.split(" ").filter((w) => w.length > 2 && !COMMON.has(w));
    const score = (n) => { const own = short(n).split(" "); return said.filter((w) => own.includes(w)).length; };
    const best = Math.max(0, ...names.map(score));
    return best ? names.filter((n) => score(n) === best) : [];
  };

  // The first rule that fits wins, so the narrow ones come first.
  const RULES = [
    ["clearing", /\b(undo|undone|restore|recover|recycle)\b|\bhow\b.*\b(clearing|clear|deleting|it) works?\b/],
    ["labels", /\b(labels?|rebuildable|your call|keep)\b/, /\b(mean|means|meaning|explain|labels?|what is|what's|what should|which should)\b/],
    ["scan", /\bwhen\b.*\bscan(ned)?\b|\bhow long\b.*\bscan\b|\bhow old\b|\bhow many (files|folders)\b/],
    ["cleared", /\b(already|so far|have i|did i|did you|have you|has been)\b|\bclean(ing)?[- ]?(up )?history\b|\bclearing history\b/, /\b(clear|cleared|clean|cleaned|clean-up|cleaning|clearing|freed|delete|deleted|remove|removed)\b/],
    ["hidden", /\b(hidden|refused|missing|can't you see|can you not see|cannot see|can't see|not see|couldn't see|invisible)\b/],
    ["biggest", /\bwhy\b/, /\bfull\b/],
    ["full", /\b(when|how long|how soon|how many days)\b/, /\b(full|fill|fills|run out|runs out|running out|last|left)\b/],
    ["full", /\b(is|will|does|almost|nearly|getting)\b.*\b(full|fill|fill up|run out)\b/],
    ["agent", /\b(codex|claude|agents?)\b/, /\b(make|made|create|created|leave|left|by|from|belongs?|build|built|write|wrote|generated?|worktrees?)\b/],
    ["biggest", /\bwhere\b.*\b(space|storage|room|gb|gigabytes|disk|drive)\b.*\b(go|gone|went)\b/],
    ["safe", /\b(safe|ok|okay|can i|could i|should i|may i|rebuildable|rebuilt|keep)\b/, /\b(delete|remove|clear|clean|rebuildable|rebuilt|safe|keep|get rid)\b/],
    ["clear", /\b(clear|clean|delete|remove|free up|make room|make space|reclaim|rebuildable|rebuilt|get back)\b/],
    ["busiest", /\b(busiest|which day|what day)\b/],
    ["grew", /\b(grew|grow|grows|grown|growing|growth|new|added|adds|add|changed|change|increased?|filled|fills|filling|eating|ate|happened)\b/],
    ["biggest", /\bwhy\b/, /\b(big|large)\b/],
    ["free", /\b(free|left|remaining|available)\b/],
    ["biggest", /\b(biggest|largest|most|top|heaviest|hogs?|hogging|taking|takes|using|uses|fills)\b/],
    ["size", /\b(how big|how large|how much|size|where|find|show)\b/],
  ];

  /** `names` are the projects and causes of the last scan. */
  const understand = (question, names) => {
    const said = question.slice(0, 300);
    // For a pasted path, its last folder is what counts.
    const path = said.match(/[a-z]:\\[^"<>|?*]+/i)?.[0].replace(/[\\.,! ]+$/, "").toLowerCase();
    const last = path?.split("\\").at(-1).split(" ")[0];
    const text = plain(path ? said.toLowerCase().replace(path, " ") : said);
    if (!text && !last) return null;
    const found = path ? [] : named(spaced(text), names);
    let kind = RULES.find(([, ...tests]) => tests.every((t) => t.test(text)))?.[0];
    const rest = last ?? text.split(" ").filter((w) => !COMMON.has(w) && !/^\d+$/.test(w)).join(" ");
    if (["labels", "scan"].includes(kind) && found.length) kind = "safe";
    if (kind === "clear" && (found.length || (rest && /^(can|could|should|may|is|are)\b/.test(text)))) kind = "safe";
    if (kind === "safe" && !found.length && !rest) kind = "clear";
    if (["biggest", "free", "full"].includes(kind) && found.length) kind = "size";
    if (path && kind !== "safe") kind = "size";
    // A name and nothing else. A long sentence that no rule knows is something else.
    if (!kind && (found.length || /[_.]/.test(rest) || (rest && text.split(" ").length <= 3))) kind = "size";
    if (kind === "size" && !found.length && !rest) kind = "biggest";
    const period = /\btoday\b/.test(text) ? 0 : /\b(last scan|since)\b/.test(text) ? 1 : 2;
    const agent = /\bcodex\b/.test(text) ? "Codex" : /\bclaude\b/.test(text) ? "Claude Code" : null;
    return { kind: kind ?? "unknown", names: found, thing: rest, path: path ?? null, period, agent };
  };
  return { understand };
})();
if (typeof module !== "undefined") module.exports = Ask;

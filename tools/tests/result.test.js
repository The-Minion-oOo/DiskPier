const test = require("node:test");
const assert = require("node:assert/strict");
const { sort, title, part, state } = require("../../src-tauri/ui/result.js");

const size = (bytes) => `${bytes} B`;
const done = (bytes, shared = 0) => ({ problem: null, unfinished: false, bytes, shared, kept: 0, parts: [] });
const blocked = { problem: "Open", unfinished: false, bytes: 0, shared: 0, kept: 0, parts: [] };
const stopped = { ...blocked, unfinished: true };
const partly = (bytes, shared = 0, other = "no") => ({
  ...blocked, bytes, shared, unfinished: other === "partly",
  parts: [{ name: "_cacache", bytes, went: "yes" }, { name: "_logs", bytes: 7, went: other }],
});

test("the title says what was deleted, not how much space came back", () => {
  for (const [outcomes, want] of [
    [[done(5)], "Cleared 5 B"],
    [[done(0, 9)], "Cleared, but no space came back"],
    [[done(0)], "Cleared, but no space came back"],
    // What was reported: one section is gone, and its files have names elsewhere.
    [[partly(0, 9)], "Only partly cleared"],
    [[partly(5)], "Cleared 5 B"],
    [[partly(0, 9, "partly")], "Only partly cleared"],
    [[blocked], "Nothing was cleared"],
    [[blocked, blocked], "Nothing was cleared"],
    [[stopped], "Clearing stopped partway"],
    [[], "Nothing was cleared"],
    [[done(0, 9), blocked], "Cleared, but no space came back"],
    [[done(0, 9), partly(0, 9)], "Only partly cleared"],
    [[blocked, stopped, done(3), partly(4)], "Cleared 7 B"],
  ]) assert.equal(title(outcomes, size), want, JSON.stringify(outcomes));
});

test("every folder is in exactly one list, and the lists fit the title", () => {
  const whole = done(0, 9), half = partly(5, 1), got = sort([whole, blocked, half, stopped]);
  assert.deepEqual(got.whole, [whole]);
  assert.deepEqual(got.half, [half, stopped]);
  assert.deepEqual(got.alone, [blocked]);
  assert.deepEqual([got.bytes, got.shared, got.open], [5, 10, true]);
  // All parts were blocked, so none of it is half done.
  const none = { ...blocked, parts: [{ name: "_cacache", bytes: 5, went: "no" }] };
  assert.deepEqual(sort([none]).alone, [none]);
  assert.equal(title([none], size), "Nothing was cleared");
});

test("each part says what became of it", () => {
  const { parts } = partly(0, 9, "partly");
  assert.deepEqual(parts.map((p) => part(p, size)), ["_cacache: deleted, 0 B", "_logs: stopped partway, 7 B"]);
});

test("an interrupted clearing offers only what is possible", () => {
  assert.match(state({ deleting: false, finish: true }), /^Nothing in it has been deleted yet$/);
  assert.match(state({ deleting: false, finish: false }), /only be put back$/);
  assert.match(state({ deleting: true, finish: true }), /only be finished$/);
  assert.match(state({ deleting: true, finish: false }), /only be put back$/);
});

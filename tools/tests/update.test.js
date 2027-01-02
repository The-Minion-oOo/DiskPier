const test = require("node:test");
const assert = require("node:assert/strict");
const { newest, banner, answer } = require("../../src-tauri/ui/update.js");

const offer = { id: 4, version: "0.3.0" };
const actions = (view) => banner(view, "0.1.0")?.buttons.map(([what]) => what);

test("an answer that was overtaken changes nothing", () => {
  const late = { revision: 2, offer: { id: 1, version: "0.2.0" }, job: null };
  const now = { revision: 3, offer, job: null };
  assert.equal(newest(null, late), late);
  assert.equal(newest(late, now), now);
  assert.equal(newest(now, late), now);
  const none = { revision: 4, offer: null, job: null };
  assert.equal(banner(newest(now, none), "0.1.0"), null, "the old offer is still there");
});

test("a download keeps its own number while a newer version is on offer", () => {
  const view = { revision: 9, offer, job: { version: "0.2.0", stage: "downloading", percent: 47 } };
  const { text, strong } = banner(view, "0.1.0");
  assert.match(text, /^Downloading DiskPier 0\.2\.0, 40% done\./);
  assert.equal(strong, undefined);
  assert.deepEqual(actions(view), ["stop-update"]);
  // It doesn't make up a number if the server didn't say how much there is.
  assert.doesNotMatch(banner({ ...view, job: { ...view.job, percent: null } }, "0.1.0").text, /%|null/);
});

test("after a failure, the same buttons are back", () => {
  const before = { revision: 1, offer, job: null };
  const during = { revision: 2, offer, job: { version: "0.3.0", stage: "waiting", percent: null } };
  const after = { revision: 3, offer, job: null };
  assert.deepEqual(actions(before), ["news", "later", "update"]);
  assert.deepEqual(actions(during), ["stop-update"]);
  assert.deepEqual(actions(newest(newest(before, during), after)), ["news", "later", "update"]);
  // Once the installer starts, there's nothing left to cancel.
  assert.deepEqual(actions({ ...during, job: { ...during.job, stage: "starting" } }), []);
});

test("says what came out only to somebody who asked", () => {
  for (const ended of ["newer", "newest", "skipped"]) assert.equal(answer(ended, false, "0.1.0"), "");
  assert.equal(answer("newer", true, "0.1.0"), "", "the offer itself says so");
  assert.match(answer("newest", true, "0.1.0"), /0\.1\.0 is the newest/);
  assert.match(answer("skipped", true, "0.1.0"), /already/);
});

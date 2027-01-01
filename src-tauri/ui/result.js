"use strict";
// How a clearing went, in words. Rust says what happened to each folder and each part of it.
const Result = (() => {
  const sum = (list, f) => list.reduce((n, x) => n + f(x), 0);
  const went = (o) => !o.problem || o.parts.some((p) => p.went === "yes");

  // Three things that aren't the same: what was deleted, the space that should come back,
  // and the free space that Windows sees. Only the first one decides what is said here.
  const sort = (outcomes) => ({
    whole: outcomes.filter((o) => !o.problem),
    half: outcomes.filter((o) => o.problem && (went(o) || o.unfinished)),
    alone: outcomes.filter((o) => o.problem && !went(o) && !o.unfinished),
    bytes: sum(outcomes, (o) => o.bytes),
    shared: sum(outcomes, (o) => o.shared),
    open: outcomes.some((o) => o.unfinished),
  });

  const title = (outcomes, size) => {
    const { half, bytes, open } = sort(outcomes);
    if (!outcomes.some(went)) return open ? "Clearing stopped partway" : "Nothing was cleared";
    if (bytes > 0) return `Cleared ${size(bytes)}`;
    return half.length ? "Only partly cleared" : "Cleared, but no space came back";
  };

  const PART = { yes: "deleted", no: "still there", partly: "stopped partway" };
  const part = (p, size) => `${p.name}: ${PART[p.went]}, ${size(p.bytes)}`;

  // What can be done about a clearing that was interrupted.
  const state = ({ deleting, finish }) =>
    !deleting ? (finish ? "Nothing in it has been deleted yet" : "Nothing in it has been deleted, so it can only be put back")
      : finish ? "Partly deleted, so it can only be finished"
      : "Partly deleted. DiskPier can't tell any more what you agreed to, so what is left can only be put back";

  return { sort, title, part, state };
})();
if (typeof module !== "undefined") module.exports = Result;

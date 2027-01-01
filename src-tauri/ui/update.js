"use strict";
// What the page says about a newer version. Rust decides, and this only puts it into words.
const Update = (() => {
  // Answers can overtake each other on their way here. The later state has the higher number.
  const newest = (had, got) => (!had || got.revision >= had.revision ? got : had);

  // `null` if there is nothing to say. A button has an action, a text, and whether it's the main one.
  const banner = (view, version) => {
    const { job, offer } = view ?? {};
    const stop = [["stop-update", "Cancel"]];
    if (job?.stage === "waiting") return { text: `DiskPier ${job.version} is ready. It is installed once the clearing is over and you have closed its window.`, buttons: stop };
    if (job?.stage === "starting") return { text: `Installing DiskPier ${job.version}. DiskPier closes and opens again.`, buttons: [] };
    // In steps of ten, so that a screen reader doesn't read out a hundred of them.
    if (job) return { text: `Downloading DiskPier ${job.version}${job.percent == null ? "" : `, ${Math.floor(job.percent / 10) * 10}% done`}. DiskPier closes to install it and opens again.`, buttons: stop };
    if (!offer) return null;
    return { strong: `DiskPier ${offer.version} is available.`, text: `You have ${version}.`, buttons: [["news", "What's new"], ["later", "Later"], ["update", "Update", true]] };
  };

  // What to say after a check. One that nobody asked for stays silent.
  const answer = (ended, asked, version) =>
    !asked || ended === "newer" ? "" : ended === "newest" ? `DiskPier ${version} is the newest version.` : "DiskPier is already looking for updates.";

  return { newest, banner, answer };
})();
if (typeof module !== "undefined") module.exports = Update;

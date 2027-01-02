//! What one scan found, in the form the window needs. The scan runs in a process of
//! its own and leaves this in a file, so its memory is given back when it ends.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use diskpier_core::{Agent, DAYS, Report, Scan, Space, Verdict, history::Period, save::save};
use serde::{Deserialize, Serialize};

/// Changes whenever the form of the file does, so an old one is never misread.
const VERSION: u32 = 1;
/// Smaller folders are counted in the folder that holds them, but not listed.
const SMALL: u64 = 1 << 20;
/// The most rows sent for one folder or search.
const ROWS: usize = 200;

/// Bytes that are Rebuildable, Your call and Keep, in that order.
type By = [u64; 3];

#[derive(Serialize, Deserialize)]
pub struct Results {
    version: u32,
    #[serde(flatten)]
    pub summary: Summary,
    items: Vec<Item>,
    tree: Vec<Node>,
}

/// Everything the first page shows.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// When the scan started. It also tells one scan's numbers from another's.
    pub at: i64,
    pub drive: char,
    /// All of it, and only the part that reads folders. Older files have that one in the
    /// first place.
    seconds: f64,
    #[serde(default)]
    reading: f64,
    total: u64,
    pub free: u64,
    files: u64,
    pub folders: u64,
    /// Used space that the scan couldn't see.
    hidden: u64,
    refused: u64,
    /// For today, the last scan and this week: whether it is known at all, and the
    /// time of the scan it was compared with.
    periods: [Option<Since>; 3],
    /// The same for the number of days the person chose. Older files don't have it.
    #[serde(default)]
    own: Option<Own>,
    causes: Vec<Cause>,
    /// Bytes added in the last 7 days, going by file dates.
    added: By,
    pub ready: u64,
    /// The biggest things that can be cleared, as numbers for [`Results::items`].
    top: Vec<Item>,
}

#[derive(Serialize, Deserialize)]
struct Since {
    at: Option<i64>,
}

/// The person's own number of days, as it was during the scan.
#[derive(Serialize, Deserialize)]
struct Own {
    days: u8,
    at: Option<i64>,
}

#[derive(Serialize, Deserialize)]
struct Cause {
    /// Its number in this scan.
    id: u32,
    name: String,
    size: u64,
    by: By,
    grown: [i64; 3],
    /// Growth in the number of days in [`Own`].
    #[serde(default)]
    own: i64,
    /// Bytes by age of the files in days, without the zeroes at the end.
    days: Vec<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Item {
    id: usize,
    cause: u32,
    name: String,
    what: String,
    path: PathBuf,
    verdict: usize,
    why: Vec<String>,
    warnings: Vec<String>,
    agent: Option<String>,
    size: u64,
    kept: Vec<(String, u64)>,
    /// Cleared since the scan.
    #[serde(default)]
    gone: bool,
}

#[derive(Serialize, Deserialize)]
struct Node {
    name: String,
    parent: u32,
    size: u64,
    week: u64,
    by: By,
}

#[derive(Serialize)]
pub struct Row<'a> {
    id: usize,
    name: &'a str,
    size: u64,
    week: u64,
    by: By,
    verdict: usize,
    /// Whether there are folders in it to list.
    more: bool,
    /// Only for search results, which can be anywhere.
    path: Option<String>,
}

#[derive(Serialize)]
pub struct Rows<'a> {
    rows: Vec<Row<'a>>,
    /// Size of what isn't listed: loose files and small folders.
    rest: u64,
}

/// This file is there while the results can't be trusted.
fn stale(file: &Path) -> PathBuf {
    file.with_extension("stale")
}

fn read(file: &Path) -> Option<Vec<u8>> {
    // If it can't be told, they can't be trusted either.
    let trusted = stale(file).try_exists().is_ok_and(|stale| !stale);
    trusted.then(|| fs::read(file).ok())?
}

impl Results {
    pub fn new(
        drive: char,
        scan: &Scan,
        report: &Report,
        (periods, days): ([Option<Period>; 4], u8),
        space: Space,
    ) -> Self {
        let count = scan.folders.len();
        // Everything counts as Keep, unless it is in a folder with another label.
        let mut label = vec![Verdict::Keep as usize; count];
        let mut own_label = vec![None; count];
        for item in &report.items {
            own_label[item.folder as usize] = Some(item.verdict as usize);
        }
        let grown = |p: usize, id: u32| periods[p].as_ref().map_or(0, |p| p.grown[id as usize]);
        let mut causes: Vec<Cause> = (0u32..)
            .zip(&report.causes)
            .map(|(id, name)| Cause {
                id,
                name: name.clone(),
                size: 0,
                by: [0; 3],
                grown: [0, 1, 2].map(|p| grown(p, id)),
                own: grown(3, id),
                days: Vec::new(),
            })
            .collect();
        let (mut by, mut week) = (vec![[0; 3]; count], vec![0; count]);
        let mut added = [0; 3];
        for (i, f) in scan.folders.iter().enumerate() {
            label[i] = own_label[i].unwrap_or(label[f.parent as usize]);
            by[i][label[i]] = f.own;
            let cause = &mut causes[report.cause[i] as usize];
            cause.size += f.own;
            cause.by[label[i]] += f.own;
            for (age, bytes) in &f.recent {
                let age = usize::from(*age);
                if age >= cause.days.len() {
                    cause.days.resize((age + 1).min(DAYS), 0);
                }
                if let Some(day) = cause.days.get_mut(age) {
                    *day += bytes;
                }
                if age < 7 {
                    week[i] += bytes;
                    added[label[i]] += bytes;
                }
            }
        }
        // Parents come first, so going backwards adds each folder to the one above it.
        for i in (1..count).rev() {
            let up = scan.folders[i].parent as usize;
            week[up] += week[i];
            let below = by[i];
            by[up].iter_mut().zip(below).for_each(|(sum, b)| *sum += b);
        }
        causes.retain(|c| c.size > 0 || c.grown != [0; 3] || c.own != 0);

        let mut index = vec![0u32; count];
        let mut tree = Vec::new();
        for (i, f) in scan.folders.iter().enumerate() {
            if i == 0 || f.total >= SMALL {
                index[i] = tree.len() as u32;
                tree.push(Node {
                    name: f.name.to_string(),
                    parent: index[f.parent as usize],
                    size: f.total,
                    week: week[i],
                    by: by[i],
                });
            }
        }
        let items: Vec<Item> = report
            .items
            .iter()
            .enumerate()
            .map(|(id, i)| Item {
                id,
                cause: report.cause[i.folder as usize],
                name: i.project.clone(),
                what: i.what.to_owned(),
                path: i.path.clone(),
                verdict: i.verdict as usize,
                why: i.why.clone(),
                warnings: i.warnings.clone(),
                agent: i.agent.map(|a| {
                    match a {
                        Agent::ClaudeCode => "Claude Code",
                        Agent::Codex => "Codex",
                        Agent::Cursor => "Cursor",
                        Agent::GrokBuild => "Grok Build",
                    }
                    .to_owned()
                }),
                size: i.bytes,
                kept: i
                    .kept
                    .iter()
                    .map(|k| {
                        let inside = k.path.strip_prefix(&i.path).unwrap_or(&k.path);
                        (inside.display().to_string(), k.bytes)
                    })
                    .collect(),
                gone: false,
            })
            .collect();
        let [today, last, week, own] = periods;
        let summary = Summary {
            at: scan.at,
            drive,
            seconds: scan.time.as_secs_f64(),
            reading: scan.time.as_secs_f64(),
            total: space.total,
            free: space.free,
            files: scan.files,
            folders: count as u64,
            hidden: (space.total - space.free).saturating_sub(scan.folders[0].total),
            refused: scan.folders.iter().filter(|f| f.unreadable).count() as u64,
            periods: [today, last, week].map(|p| p.map(|p| Since { at: p.since })),
            own: own.map(|p| Own { days, at: p.since }),
            causes,
            added,
            ready: 0,
            top: Vec::new(),
        };
        let mut results = Self {
            version: VERSION,
            summary,
            items,
            tree,
        };
        results.rank();
        results
    }

    /// The scan before it stays until all of this one is on the drive.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        save(file, &file.with_extension("tmp"), |out| {
            serde_json::to_writer(out, self).map_err(io::Error::from)
        })?;
        match fs::remove_file(stale(file)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Says on the drive that a file won't be true any more, before that happens. Nobody
    /// reads it until [`Results::save`] has worked again, even after a crash.
    pub fn doubt(file: &Path) -> io::Result<()> {
        fs::File::create(stale(file))?.sync_all()
    }

    /// How long the whole scan took, from the start to when it is ready to be saved.
    pub fn took(&mut self, time: Duration) {
        self.summary.seconds = time.as_secs_f64();
    }

    /// `None` if there is none yet, or it is stale, damaged or from another version.
    pub fn load(file: &Path) -> Option<Self> {
        let results: Self = serde_json::from_slice(&read(file)?).ok()?;
        let whole = results.version == VERSION
            && !results.tree.is_empty()
            && (results.tree.iter().enumerate()).all(|(i, n)| (n.parent as usize) < i.max(1));
        whole.then_some(results)
    }

    /// When the scan in a file was made.
    pub fn time(file: &Path) -> Option<i64> {
        #[derive(Deserialize)]
        struct Time {
            at: i64,
        }
        let time: Time = serde_json::from_slice(&read(file)?).ok()?;
        Some(time.at)
    }

    /// Everything of one cause, or everything that can be cleared.
    pub fn items(&self, cause: Option<u32>) -> Vec<&Item> {
        let wanted = |i: &&Item| !i.gone && cause.map_or(i.verdict == 0, |c| i.cause == c);
        self.items.iter().filter(wanted).collect()
    }

    /// Everything a coding agent made, whether it can be cleared or not.
    pub fn made_by(&self, agent: &str) -> Vec<&Item> {
        let wanted = |i: &&Item| !i.gone && i.agent.as_deref() == Some(agent);
        self.items.iter().filter(wanted).collect()
    }

    /// Every project with the bytes in it that can be cleared.
    pub fn rebuildable(&self) -> impl Iterator<Item = (&str, u64)> {
        let causes = self.summary.causes.iter();
        causes.map(|c| (&*c.name, c.by[0]))
    }

    /// Where something is, if it is something that can be cleared.
    pub fn clearable(&self, id: usize) -> Option<PathBuf> {
        let item = self.items.get(id)?;
        (item.verdict == 0 && !item.gone).then(|| item.path.clone())
    }

    /// Takes what was cleared off the lists, until the next scan. Each one comes with the
    /// bytes that went if some of it is still there, and `None` if all of it went.
    pub fn cleared(&mut self, done: &[(usize, Option<u64>)], free: u64) {
        for (id, some) in done {
            let Some(item) = self.items.get_mut(*id).filter(|i| !i.gone) else {
                continue;
            };
            let bytes = some.unwrap_or(item.size).min(item.size);
            item.gone = some.is_none();
            if !item.gone {
                item.size -= bytes;
            }
            if let Some(c) = self.summary.causes.iter_mut().find(|c| c.id == item.cause) {
                c.size = c.size.saturating_sub(bytes);
                c.by[0] = c.by[0].saturating_sub(bytes);
            }
        }
        self.summary.free = free;
        self.rank();
    }

    fn rank(&mut self) {
        let ready = self.items.iter().filter(|i| i.verdict == 0 && !i.gone);
        self.summary.ready = ready.clone().map(|i| i.size).sum();
        self.summary.top = ready.take(6).cloned().collect();
    }

    pub fn item_path(&self, id: usize) -> Option<PathBuf> {
        self.items.get(id).map(|i| i.path.clone())
    }

    pub fn folder_path(&self, id: usize) -> Option<PathBuf> {
        let mut names = vec![&*self.tree.get(id)?.name];
        let mut at = id;
        while at != 0 {
            at = self.tree[at].parent as usize;
            names.push(&self.tree[at].name);
        }
        Some(names.iter().rev().collect())
    }

    fn row(&self, id: usize) -> Row<'_> {
        let n = &self.tree[id];
        // What most of it is. On a tie, the more careful label.
        let verdict = (0..3).max_by_key(|v| (n.by[*v], *v)).unwrap_or(2);
        let mut below = self.tree.iter().skip(id + 1);
        Row {
            id,
            name: &n.name,
            size: n.size,
            week: n.week,
            by: n.by,
            verdict,
            more: below.any(|c| c.parent as usize == id),
            path: None,
        }
    }

    /// The scanned drive itself.
    pub fn top(&self) -> Row<'_> {
        self.row(0)
    }

    /// The folders in one folder, biggest first.
    pub fn inside(&self, id: usize) -> Option<Rows<'_>> {
        let size = self.tree.get(id)?.size;
        let mut found: Vec<usize> = (id + 1..self.tree.len())
            .filter(|c| self.tree[*c].parent as usize == id)
            .collect();
        found.sort_by_key(|c| std::cmp::Reverse(self.tree[*c].size));
        found.truncate(ROWS);
        let rows: Vec<Row> = found.into_iter().map(|c| self.row(c)).collect();
        let listed: u64 = rows.iter().map(|r| r.size).sum();
        Some(Rows {
            rows,
            rest: size.saturating_sub(listed),
        })
    }

    pub fn find(&self, text: &str) -> Vec<Row<'_>> {
        let text = text.trim().to_lowercase();
        let mut found: Vec<usize> = (1..self.tree.len())
            .filter(|i| self.tree[*i].name.to_lowercase().contains(&text))
            .collect();
        found.sort_by_key(|i| std::cmp::Reverse(self.tree[*i].size));
        found.truncate(ROWS);
        let path = |i| self.folder_path(i).map(|p| p.display().to_string());
        found
            .into_iter()
            .map(|i| Row {
                path: path(i),
                ..self.row(i)
            })
            .collect()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use diskpier_core::{Control, Places, history, report, scan, space};
    use std::os::windows::fs::OpenOptionsExt;

    /// A made-up project in a new folder, scanned for real.
    pub fn sample(name: &str) -> (PathBuf, Results) {
        // The temporary folder may have a short name such as `RUNNER~1`, and a scan
        // gives the full one.
        let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
        let temp = temp.to_str().unwrap().trim_start_matches(r"\\?\");
        let top = Path::new(temp).join(format!("diskpier-app-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let put = |file: &str, size: usize| {
            let file = top.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, vec![7; size]).unwrap();
        };
        put(r"code\app\.git\HEAD", 10);
        put(r"code\app\Cargo.toml", 10);
        put(r"code\app\src\main.rs", 3 << 20);
        put(r"code\app\art\big.bin", 5 << 20);
        put(r"small\a.txt", 5000);
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";
        put(r"code\tool\Cargo.toml", 10);
        put(r"code\tool\target\debug\deps\a.rlib", 4 << 20);
        put(r"code\tool\target\.rustc_info.json", 2);
        fs::write(top.join(r"code\tool\target\CACHEDIR.TAG"), tag).unwrap();
        let found = scan(&top, &Control::default()).unwrap();
        let home = top.clone();
        let places = Places {
            local: home.join(r"AppData\Local"),
            roaming: home.join(r"AppData\Roaming"),
            system: Vec::new(),
            synced: Vec::new(),
            home,
        };
        let report = report(&found, &places);
        let periods = history::periods(&found, &report, &top.join("none"), "X", 30);
        let results = Results::new('X', &found, &report, (periods, 30), space(&top).unwrap());
        (top, results)
    }

    #[test]
    fn sizes_add_up_and_survive_saving() {
        let (top, results) = sample("sizes");
        let whole = results.top().size;
        assert!(whole > 8 << 20);
        let causes: u64 = results.summary.causes.iter().map(|c| c.size).sum();
        assert_eq!(causes, whole);
        assert_eq!(results.tree[0].by.iter().sum::<u64>(), whole);
        for id in 0..results.tree.len() {
            let inside = results.inside(id).unwrap();
            let listed: u64 = inside.rows.iter().map(|r| r.size).sum();
            assert_eq!(listed + inside.rest, results.tree[id].size);
        }
        // Everything was made just now, and there is no earlier scan.
        assert_eq!(results.tree[0].week, whole);
        assert_eq!(results.summary.added.iter().sum::<u64>(), whole);
        assert!(results.summary.periods[1].is_none());
        let own = results.summary.own.as_ref().unwrap();
        assert_eq!((own.days, own.at), (30, None));
        assert_eq!(
            results.summary.causes.iter().map(|c| c.own).sum::<i64>(),
            whole as i64
        );

        let file = top.join("results.json");
        results.save(&file).unwrap();
        let again = Results::load(&file).unwrap();
        assert_eq!(
            serde_json::to_string(&again).unwrap(),
            serde_json::to_string(&results).unwrap()
        );
        // A file from before there was a choice of days.
        let mut old: serde_json::Value = serde_json::to_value(&results).unwrap();
        old.as_object_mut().unwrap().remove("own");
        old["causes"][0].as_object_mut().unwrap().remove("own");
        fs::write(&file, old.to_string()).unwrap();
        assert!(Results::load(&file).unwrap().summary.own.is_none());
        results.save(&file).unwrap();
        for bad in [
            "",
            "{}",
            "[1",
            &fs::read_to_string(&file)
                .unwrap()
                .replace("\"version\":1", "\"version\":0"),
        ] {
            fs::write(&file, bad).unwrap();
            assert!(Results::load(&file).is_none());
        }
        fs::remove_dir_all(top).unwrap();
    }

    /// After a clearing, the old numbers are wrong. Then the new ones can't be saved.
    #[test]
    fn stale_results_are_not_read_until_a_scan_has_saved_new_ones() {
        let (top, mut results) = sample("stale");
        let file = top.join("last-scan-X.json");
        results.save(&file).unwrap();
        let old = fs::read(&file).unwrap();
        Results::doubt(&file).unwrap();
        // The program ends here. The next start finds no results, so it scans.
        assert!(Results::load(&file).is_none() && Results::time(&file).is_none());
        assert_eq!(fs::read(&file).unwrap(), old, "the old file is damaged");

        results.summary.free = 5;
        // The draft's place is taken, so nothing can be written.
        fs::create_dir(file.with_extension("tmp")).unwrap();
        assert!(results.save(&file).is_err());
        fs::remove_dir(file.with_extension("tmp")).unwrap();
        // Somebody has the old file open, so the new one can't get its name.
        let open = fs::OpenOptions::new().read(true).share_mode(1).open(&file);
        assert!(results.save(&file).is_err());
        drop(open);
        assert!(!file.with_extension("tmp").exists());
        assert!(Results::load(&file).is_none() && Results::time(&file).is_none());
        assert_eq!(fs::read(&file).unwrap(), old, "the old file is damaged");

        results.save(&file).unwrap();
        assert_eq!(Results::load(&file).unwrap().summary.free, 5);
        assert!(Results::time(&file).is_some());
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn search_gives_full_paths_and_leaves_out_small_folders() {
        let (top, results) = sample("search");
        let found = results.find(" ART ");
        assert_eq!(found.len(), 1);
        let path = top.join(r"code\app\art");
        assert_eq!(found[0].path.as_deref(), path.to_str());
        assert_eq!(results.folder_path(found[0].id).unwrap(), path);
        assert!(results.find("small").is_empty());
        assert!(results.folder_path(9999).is_none() && results.inside(9999).is_none());
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn only_rebuildable_things_can_be_cleared_and_only_once() {
        let (top, mut results) = sample("clear");
        let target = top.join(r"code\tool\target");
        let id = results.items.iter().position(|i| i.path == target).unwrap();
        for (n, item) in results.items.iter().enumerate() {
            assert_eq!(results.clearable(n).is_some(), item.verdict == 0);
        }
        assert_eq!(results.clearable(id), Some(target));
        assert!(results.clearable(9999).is_none());

        let (size, ready) = (results.items[id].size, results.summary.ready);
        let whole = |r: &Results| r.summary.causes.iter().map(|c| c.size).sum::<u64>();
        let before = whole(&results);
        // Only a part of it at first.
        results.cleared(&[(id, Some(1000))], 6);
        assert_eq!(results.items[id].size, size - 1000);
        assert_eq!(results.summary.ready, ready - 1000);
        assert_eq!(whole(&results), before - 1000);
        assert!(results.clearable(id).is_some());
        // Twice, as if a page asked again.
        results.cleared(&[(id, None), (9999, None)], 5);
        results.cleared(&[(id, None)], 5);
        assert!(results.clearable(id).is_none());
        assert!(results.items(None).iter().all(|i| i.id != id));
        assert_eq!(results.summary.ready, ready - size);
        assert_eq!(whole(&results), before - size);
        assert_eq!(results.summary.free, 5);
        fs::remove_dir_all(top).unwrap();
    }
}

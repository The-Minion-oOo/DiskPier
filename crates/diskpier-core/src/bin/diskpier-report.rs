//! Prints what grew and what can be rebuilt. Changes none of your files.

use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use diskpier_core::{
    Agent, Control, Places, Report, Scan, Verdict, history, local_offset, peak_memory, report,
    scan, space,
};

const HELP: &str = "Usage: diskpier-report [drive] [--no-save] [--tsv]

  drive      Which drive to look at (default C:\\)
  --no-save  Don't add this scan to DiskPier's history
  --tsv      Print only the labels, as plain columns

Reads only. The one thing it writes is its own history file.";

fn gb(bytes: f64) -> String {
    let gb = bytes.abs() / f64::from(1u32 << 30);
    if gb >= 99.95 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

fn main() -> ExitCode {
    let (mut drive, mut save, mut tsv) = ('C', true, false);
    for arg in env::args().skip(1) {
        match &*arg {
            "--no-save" => save = false,
            "--tsv" => tsv = true,
            a if a.trim_end_matches(['\\', '/', ':']).len() == 1
                && a.starts_with(|c: char| c.is_ascii_alphabetic()) =>
            {
                drive = a.chars().next().unwrap_or('C').to_ascii_uppercase();
            }
            "--help" | "-h" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("I don't know {other}\n\n{HELP}");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(places) = Places::from_env() else {
        eprintln!("Couldn't find your user folder.");
        return ExitCode::FAILURE;
    };
    let root = PathBuf::from(format!("{drive}:\\"));
    let result = match scan(&root, &Control::default()) {
        Ok(result) => result,
        Err(e) => {
            eprintln!("Couldn't scan {}: {e}", root.display());
            return ExitCode::FAILURE;
        }
    };
    let started = Instant::now();
    let report = report(&result, &places);
    let labelled = started.elapsed();
    if tsv {
        print_tsv(&report);
        return ExitCode::SUCCESS;
    }

    let folder = places.local.join("DiskPier").join("history");
    let volume = history::volume(drive, &result);
    print_growth(&result, &report, &folder, &volume);
    print_labels(&report);
    println!(
        "\nScan {:.1} s, labels {:.1} s, {} MB of memory at most.",
        result.time.as_secs_f64(),
        labelled.as_secs_f64(),
        peak_memory() >> 20
    );
    if let Ok(s) = space(&root) {
        println!("{} free of {}.", gb(s.free as f64), gb(s.total as f64));
    }
    if save {
        match history::save(&folder, &volume, &history::Snapshot::new(&result, &report)) {
            Ok(path) => {
                history::prune(&folder, &volume, result.at, local_offset());
                let size = path.metadata().map_or(0, |m| m.len());
                println!("Saved to history: {} KB.", size >> 10);
            }
            Err(e) => {
                eprintln!("Couldn't save the history: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

fn print_growth(scan: &Scan, report: &Report, folder: &Path, volume: &str) {
    let mut sizes = vec![0u64; report.causes.len()];
    for (f, cause) in scan.folders.iter().zip(&report.cause) {
        sizes[*cause as usize] += f.own;
    }
    let titles = ["today", "since your last scan", "this week"];
    for (title, period) in titles
        .into_iter()
        .zip(history::periods(scan, report, folder, volume, 7))
    {
        let Some(period) = period else { continue };
        let (verb, how) = match period.since {
            Some(_) => ("What changed", "measured"),
            None => ("What was added", "estimated from file dates"),
        };
        let grown = period.grown;
        let mut order: Vec<usize> = (0..grown.len())
            .filter(|i| grown[*i].abs() >= 50 << 20)
            .collect();
        order.sort_by_key(|i| std::cmp::Reverse(grown[*i].abs()));
        println!(
            "\n{verb} {title} ({how}): {}{}",
            sign(grown.iter().sum()),
            gb(grown.iter().sum::<i64>() as f64)
        );
        for i in order.into_iter().take(12) {
            println!(
                "  {:>9}  {} ({} in all)",
                format!("{}{}", sign(grown[i]), gb(grown[i] as f64)),
                report.causes[i],
                gb(sizes[i] as f64)
            );
        }
    }
}

fn sign(n: i64) -> &'static str {
    if n < 0 { "-" } else { "+" }
}

fn print_labels(report: &Report) {
    for (verdict, title) in [
        (Verdict::Rebuildable, "Rebuildable"),
        (Verdict::YourCall, "Your call"),
        (Verdict::Keep, "Keep"),
    ] {
        let items: Vec<_> = report
            .items
            .iter()
            .filter(|i| i.verdict == verdict)
            .collect();
        println!(
            "\n{title}: {} in {} places",
            gb(items.iter().map(|i| i.bytes as f64).sum()),
            items.len()
        );
        for i in items.iter().take(15) {
            println!(
                "  {:>9}  {}: {}\n             {}",
                gb(i.bytes as f64),
                i.project,
                i.what,
                i.path.display()
            );
        }
    }
}

fn print_tsv(report: &Report) {
    for i in &report.items {
        let agent = match i.agent {
            Some(Agent::ClaudeCode) => "Claude Code",
            Some(Agent::Codex) => "Codex",
            Some(Agent::Cursor) => "Cursor",
            Some(Agent::GrokBuild) => "Grok Build",
            None => "",
        };
        let kept: Vec<String> = i
            .kept
            .iter()
            .map(|k| format!("{}|{}", k.bytes, k.path.display()))
            .collect();
        println!(
            "{:?}\t{}\t{}\t{}\t{agent}\t{}\t{}\t{}\t{}",
            i.verdict,
            i.bytes,
            i.what,
            i.project,
            i.path.display(),
            i.why.join(" "),
            i.warnings.join("; "),
            kept.join(";")
        );
    }
}

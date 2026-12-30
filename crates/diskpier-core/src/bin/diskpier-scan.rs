//! Prints the biggest folders on a drive. Reads only; changes nothing.

use std::{
    env,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
    time::Duration,
};

use diskpier_core::{Control, Scan, peak_memory, scan, space};

const HELP: &str = "Usage: diskpier-scan [folder] [--depth N] [--tsv]

  folder     Where to look (default C:\\)
  --depth N  How many levels to show (default 3)
  --tsv      Print bytes and paths as plain columns, for comparing scans

Reads names and sizes only. It never changes a file.";

fn gb(bytes: u64) -> String {
    let gb = bytes as f64 / (1u64 << 30) as f64;
    if gb >= 100.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

fn main() -> ExitCode {
    let (mut root, mut depth, mut tsv) = (None, 3usize, false);
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("--tsv") => tsv = true,
            Some("--depth") => match args.next().and_then(|n| n.to_str()?.parse().ok()) {
                Some(n) => depth = n,
                None => return fail("--depth needs a number"),
            },
            Some(s) if s.starts_with("--") => return fail(&format!("I don't know {s}")),
            _ if root.is_none() => root = Some(PathBuf::from(arg)),
            _ => return fail("Give one folder at a time"),
        }
    }
    let mut root = root.unwrap_or_else(|| PathBuf::from("C:\\"));
    // To Windows, `C:` alone means whichever folder is current on that drive.
    if root.as_os_str().len() == 2 && root.to_string_lossy().ends_with(':') {
        root.push("\\");
    }

    let (control, finished) = (Control::default(), AtomicBool::new(false));
    let result = thread::scope(|s| {
        if io::stderr().is_terminal() {
            s.spawn(|| {
                while !finished.load(Relaxed) {
                    eprint!("\r{} folders read...", control.progress());
                    let _ = io::stderr().flush();
                    thread::sleep(Duration::from_millis(100));
                }
                eprint!("\r{:40}\r", "");
            });
        }
        let result = scan(&root, &control);
        finished.store(true, Relaxed);
        result
    });
    let result = match result {
        Ok(result) => result,
        Err(e) => return fail(&format!("Couldn't scan {}: {e}", root.display())),
    };

    let mut out = io::BufWriter::new(io::stdout().lock());
    let printed = if tsv {
        print_tsv(&result, depth, &mut out)
    } else {
        print_tree(&result, depth, &root, &mut out)
    };
    match printed.and_then(|()| out.flush()) {
        // Someone closed the pipe early, for example with `| head`.
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => fail(&e.to_string()),
        _ => ExitCode::SUCCESS,
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}\n\n{HELP}");
    ExitCode::FAILURE
}

fn levels(scan: &Scan) -> Vec<usize> {
    let mut level = vec![0; scan.folders.len()];
    for i in 1..level.len() {
        level[i] = level[scan.folders[i].parent as usize] + 1;
    }
    level
}

fn print_tsv(scan: &Scan, depth: usize, out: &mut impl Write) -> io::Result<()> {
    for (i, level) in levels(scan).into_iter().enumerate() {
        if level <= depth {
            writeln!(out, "{}\t{}", scan.folders[i].total, scan.path(i))?;
        }
    }
    Ok(())
}

fn print_tree(
    scan: &Scan,
    depth: usize,
    root: &std::path::Path,
    out: &mut impl Write,
) -> io::Result<()> {
    let level = levels(scan);
    let all = scan.folders[0].total;
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); scan.folders.len()];
    for (i, f) in scan.folders.iter().enumerate().skip(1) {
        // Hide anything under 1% so the list stays short.
        if level[i] <= depth && f.total >= (all / 100).max(1) {
            children[f.parent as usize].push(i);
        }
    }
    let mut stack = vec![0];
    while let Some(i) = stack.pop() {
        let f = &scan.folders[i];
        writeln!(
            out,
            "{:>9}  {}{}",
            gb(f.total),
            "  ".repeat(level[i]),
            f.name
        )?;
        children[i].sort_unstable_by_key(|c| scan.folders[*c].total);
        stack.append(&mut children[i]);
    }
    let unreadable = scan.folders.iter().filter(|f| f.unreadable).count();
    writeln!(
        out,
        "\n{} files in {} folders, read in {:.1} seconds using {} MB of memory.",
        scan.files,
        scan.folders.len(),
        scan.time.as_secs_f64(),
        peak_memory() >> 20
    )?;
    writeln!(
        out,
        "{} counted once instead of twice, {} links not followed, {} cloud files.",
        gb(scan.repeated),
        scan.links,
        scan.cloud_files
    )?;
    writeln!(
        out,
        "{unreadable} folders couldn't be read without administrator rights."
    )?;
    if root.parent().is_none()
        && let Ok(s) = space(root)
    {
        let used = s.total - s.free;
        writeln!(
            out,
            "Windows says {} is used, so {} isn't visible here. {} is free.",
            gb(used),
            gb(used.saturating_sub(all)),
            gb(s.free)
        )?;
    }
    Ok(())
}

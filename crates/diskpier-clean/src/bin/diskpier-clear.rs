//! Clears one practice folder from the command line. Without `--yes` it only looks.
//! It can also settle a clearing that the app left unfinished.

use std::{env, path::PathBuf, process::ExitCode};

use diskpier_clean::{Preview, Store, preview};
use diskpier_core::{Places, space};

const HELP: &str = "Usage: diskpier-clear <folder> [--yes]
       diskpier-clear --leftovers [--undo | --finish]

  <folder>     Shows what clearing it would do. Changes nothing
  --yes        Clears it for good. Only below a folder holding .diskpier-practice
  --leftovers  Lists clearings that were interrupted
  --undo       Puts those folders back where that is still possible
  --finish     Finishes them";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["--leftovers"] => leftovers(None),
        ["--leftovers", "--undo"] => leftovers(Some(true)),
        ["--leftovers", "--finish"] => leftovers(Some(false)),
        [folder] if !folder.starts_with('-') => look(folder).map(drop),
        [folder, "--yes"] if !folder.starts_with('-') => clear(folder),
        _ => Err(HELP.into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn mb(bytes: i64) -> String {
    format!("{:.1} MB", bytes as f64 / f64::from(1 << 20))
}

fn places() -> Result<Places, String> {
    Places::from_env().ok_or_else(|| "Couldn't find your user folder.".into())
}

fn store() -> Result<Store, String> {
    let folder = places()?.local.join("DiskPierData").join("clearing");
    Store::practice(folder).map_err(|e| format!("Couldn't open DiskPier's own folder: {e}"))
}

fn look(folder: &str) -> Result<Preview, String> {
    let path = PathBuf::from(folder);
    if !path.is_absolute() {
        return Err("Give the folder's full path.".into());
    }
    let seen = preview(&path, &places()?).map_err(|e| e.to_string())?;
    let i = &seen.item;
    println!("{}\n{}", i.what, i.path.display());
    println!("Would be deleted for good: {}", mb(i.bytes as i64));
    if seen.shared > 0 {
        println!(
            "Shared with other folders, so no space back: {}",
            mb(seen.shared as i64)
        );
    }
    println!(
        "Would be kept: {}",
        if i.kept.is_empty() {
            "nothing in it is yours"
        } else {
            ""
        }
    );
    for k in &i.kept {
        println!("  {} ({})", k.path.display(), mb(k.bytes as i64));
    }
    for line in i.why.iter().chain(&i.warnings) {
        println!("- {line}");
    }
    Ok(seen)
}

fn clear(folder: &str) -> Result<(), String> {
    let mut store = store()?;
    let left = store.leftovers().map_err(|e| e.to_string())?;
    if !left.jobs.is_empty() || !left.lost.is_empty() {
        return Err("An earlier clearing was interrupted. See diskpier-clear --leftovers.".into());
    }
    let seen = look(folder)?;
    let done = store.clear(&seen, &places()?).map_err(|e| e.to_string())?;
    println!("\nCleared. The drive gained {}.", mb(done.freed));
    for k in &done.kept {
        println!("Kept {}", k.display());
    }
    if let Ok(s) = space(seen.item.path.ancestors().last().unwrap_or(&seen.item.path)) {
        println!("Free now: {}", mb(s.free as i64));
    }
    Ok(())
}

/// `Some(true)` undoes, `Some(false)` finishes, `None` only lists.
fn leftovers(undo: Option<bool>) -> Result<(), String> {
    let mut store = store()?;
    let left = store.leftovers().map_err(|e| e.to_string())?;
    if left.jobs.is_empty() && left.lost.is_empty() {
        println!("Nothing was interrupted.");
    }
    for job in left.jobs {
        let path = job.path.display().to_string();
        match undo {
            Some(true) if !job.deleting => {
                store.put_back(&job).map_err(|e| format!("{path}: {e}"))?;
                println!("Put back {path}");
            }
            Some(false) => {
                store.finish(job).map_err(|e| format!("{path}: {e}"))?;
                println!("Finished {path}");
            }
            _ if job.deleting => println!("{path}: deleting had begun, so it can only be finished"),
            _ => println!("{path}: can be undone or finished"),
        }
    }
    for folder in left.lost {
        println!(
            "Left alone, because its note is missing or damaged: {}",
            folder.display()
        );
    }
    Ok(())
}

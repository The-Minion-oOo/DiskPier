//! Clears one practice folder from the command line. Without `--yes` it only looks.
//! It can also settle a practice clearing that was interrupted, but never one of the
//! app's own.

use std::{env, path::PathBuf, process::ExitCode};

use diskpier_clean::{Preview, Progress, Store, preview};
use diskpier_core::{Control, Places, space};

const HELP: &str = "Usage: diskpier-clear <folder> [--yes]
       diskpier-clear --leftovers [--undo | --finish]

  <folder>     Shows what clearing it would do. Changes nothing
  --yes        Clears it for good. Only below a folder holding .diskpier-practice
  --leftovers  Lists practice clearings that were interrupted
  --undo       Puts those folders back where that is still possible
  --finish     Deletes the rest of what the preview showed, and puts back anything else";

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

/// As File Explorer counts them.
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
    println!("Should free about {}. Deleted for good", mb(i.bytes as i64));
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
    let done = store.clear(&seen, &places()?, &Control::default());
    let done = done.map_err(|e| e.to_string())?;
    println!("\nCleared {}.", mb(done.bytes as i64));
    for s in &done.sections {
        let how = match s.progress {
            Progress::Cleared => "Cleared",
            Progress::Stopped => "Stopped at",
            Progress::Untouched => "Left alone",
        };
        println!("{how} {} ({})", s.path.display(), mb(s.bytes as i64));
    }
    if done.shared > 0 {
        println!(
            "{} of it has another name elsewhere, so that space isn't free.",
            mb(done.shared as i64)
        );
    }
    println!("The drive has {} more free space.", mb(done.gained));
    for k in &done.kept {
        println!("Kept {}", k.display());
    }
    if let Ok(s) = space(seen.item.path.ancestors().last().unwrap_or(&seen.item.path)) {
        println!("Free now: {}", mb(s.free as i64));
    }
    match done.problem {
        Some(e) => Err(format!("Only some of it was cleared. {e}")),
        None => Ok(()),
    }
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
            Some(true) if !job.can_finish() => {
                store
                    .put_back_rest(&job)
                    .map_err(|e| format!("{path}: {e}"))?;
                println!("Put back what was left of {path}");
            }
            Some(false) if job.can_finish() => {
                let kept = store.finish(job).map_err(|e| format!("{path}: {e}"))?;
                println!("Finished {path}");
                for k in kept {
                    println!("Kept {}", k.display());
                }
            }
            _ => {
                let can = match (job.deleting, job.can_finish()) {
                    (false, true) => "can be undone or finished",
                    (false, false) => "can only be undone",
                    (true, true) => "deleting had begun, so it can only be finished",
                    (true, false) => "deleting had begun, and what is left can only be put back",
                };
                println!("{path}: {can}. It's in {}", store.held(&job).display());
            }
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

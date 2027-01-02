//! When something was cleared, and how much. There are no names or paths in it.
//!
//! Each folder adds a line before the note about it goes. If that fails, or the program
//! ends in between, the note stays and the line is added the next time. The number of the
//! note is in the line too, so nothing counts twice.

use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Line {
    /// When the whole clearing started, in seconds since 1970.
    pub at: u64,
    /// The space that came back.
    pub bytes: u64,
    /// Older lines stand for everything that was cleared in one go.
    pub places: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Two sections of one download cache have the same number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<u32>,
}

/// Everything that was cleared in one go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub at: u64,
    pub bytes: u64,
    pub places: usize,
}

pub fn add(file: &Path, line: &Line) -> io::Result<()> {
    let mut out = File::options()
        .create(true)
        .read(true)
        .append(true)
        .open(file)?;
    // A power cut can leave half a line, and this one shouldn't become part of it.
    let mut last = *b"\n";
    if out.metadata()?.len() > 0 {
        out.seek(SeekFrom::End(-1))?;
        out.read_exact(&mut last)?;
    }
    let text = serde_json::to_string(line)?;
    let start = if last == *b"\n" { "" } else { "\n" };
    out.write_all(format!("{start}{text}\n").as_bytes())?;
    out.sync_all()
}

/// Newest first. Lines that can't be read are passed over.
pub fn read(file: &Path) -> Vec<Entry> {
    let text = fs::read(file).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let mut out: Vec<Entry> = Vec::new();
    let (mut ids, mut places) = (HashSet::new(), HashSet::new());
    for line in text.lines() {
        let Ok(line) = serde_json::from_str::<Line>(line) else {
            continue;
        };
        let Some(id) = line.id else {
            out.push(Entry {
                at: line.at,
                bytes: line.bytes,
                places: line.places,
            });
            continue;
        };
        if !ids.insert(id) {
            continue;
        }
        let new = places.insert((line.at, line.place));
        // A folder that is finished later belongs to the clearing it was part of.
        match out.iter_mut().find(|e| e.at == line.at) {
            Some(e) => {
                e.bytes = e.bytes.saturating_add(line.bytes);
                e.places += usize::from(new);
            }
            None => out.push(Entry {
                at: line.at,
                bytes: line.bytes,
                places: 1,
            }),
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.at));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, process};

    #[test]
    fn adds_up_lines_and_survives_damaged_ones() {
        let file = env::temp_dir().join(format!("diskpier-log-{}", process::id()));
        // One from an older version, then half a line.
        fs::write(&file, "{\"at\":5,\"bytes\":7,\"places\":3}\n{\"at\":6,\"by").unwrap();
        let line = |at, id: &str, place| Line {
            at,
            bytes: 10,
            places: 1,
            id: Some(id.into()),
            place: Some(place),
        };
        for l in [
            line(8, "a", 1),
            line(8, "b", 1),
            line(9, "d", 1),
            line(8, "c", 2),
            // The program ended before it could delete its note.
            line(8, "c", 2),
        ] {
            add(&file, &l).unwrap();
        }
        let entry = |at, bytes, places| Entry { at, bytes, places };
        let all = [entry(9, 10, 1), entry(8, 30, 2), entry(5, 7, 3)];
        assert_eq!(read(&file), all);
        // Bytes that aren't text.
        let mut raw = fs::read(&file).unwrap();
        raw.extend([0xFF, 0, b'\n']);
        fs::write(&file, raw).unwrap();
        assert_eq!(read(&file), all);
        fs::remove_file(&file).unwrap();
        assert_eq!(read(&file), []);
        // A folder with that name.
        fs::create_dir(&file).unwrap();
        assert!(add(&file, &line(1, "x", 1)).is_err());
        fs::remove_dir(&file).unwrap();
    }
}

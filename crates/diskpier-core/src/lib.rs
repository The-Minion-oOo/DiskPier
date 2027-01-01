//! What is on a drive, what grew, and what can be rebuilt.
//!
//! Scanning and labelling only read: names, sizes, dates, and a few small marker
//! files such as `CACHEDIR.TAG` and `.git`. Nothing here can change or delete a
//! person's files. The only things this crate writes are DiskPier's own files,
//! where [`history`] and [`save`] are told to.

mod git;
pub mod history;
pub mod inside;
mod label;
mod locks;
pub mod marks;
pub mod save;
mod scan;
mod win;

pub use label::{Agent, Facts, Item, Kept, Places, Report, Verdict, report, report_one};
pub use scan::{Control, DAYS, Folder, Scan, scan};
pub use win::{Entry, Space, drives, list, local_offset, on_battery, peak_memory, space, verbatim};

//! What is on a drive, what grew, and what can be rebuilt.
//!
//! Scanning and labelling only read: names, sizes, dates, and a few small marker
//! files such as `CACHEDIR.TAG` and `.git`. Nothing here can change or delete a
//! person's files. The only thing this crate writes is its own history, in the
//! folder [`history`] is given.

mod git;
pub mod history;
pub mod inside;
mod label;
pub mod marks;
mod scan;
mod win;

pub use label::{Agent, Item, Kept, Places, Report, Verdict, report};
pub use scan::{Control, DAYS, Folder, Scan, scan};
pub use win::{Space, drives, local_offset, on_battery, peak_memory, space, verbatim};

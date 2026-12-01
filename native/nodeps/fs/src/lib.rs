//! The file-system side of Sift: reading directories, and doing it off the UI
//! thread.
//!
//! | Module    | Owns                                                              |
//! |-----------|-------------------------------------------------------------------|
//! | `scan`    | [`StdScanner`]: `std::fs` behind the core's `Scanner` port        |
//! | `workers` | [`Workers`]: the core's `Backend` for listing and sorting, one short-lived thread per request |
//!
//! Failure is contained here. A directory that cannot be read is a typed
//! `ScanError`; a scanner that panics is caught and reported as one; a volume that
//! stops answering ties up its own thread and nobody else's.

#![forbid(unsafe_code)]

pub mod scan;
pub mod workers;

pub use scan::StdScanner;
pub use workers::{Workers, MAX_IN_FLIGHT};

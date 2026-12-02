//! The file-system side of Sift: reading directories and changing what is in
//! them, off the UI thread.
//!
//! | Module       | Owns                                                           |
//! |--------------|----------------------------------------------------------------|
//! | `scan`       | [`StdScanner`]: `std::fs` behind the core's `Scanner` port     |
//! | `workers`    | [`Workers`]: the core's `Backend` for listing and sorting, one short-lived thread per request |
//! | `ops`        | making folders, renaming, copying and moving, with `std::fs`   |
//! | `operations` | [`Operations`]: the core's `Backend` for those, one thread per operation, with progress and a way to stop |
//!
//! Failure is contained here. A directory that cannot be read is a typed
//! `ScanError`; a scanner that panics is caught and reported as one; a volume that
//! stops answering ties up its own thread and nobody else's.

#![forbid(unsafe_code)]

pub mod operations;
pub mod ops;
pub mod scan;
pub mod workers;

pub use operations::{Operations, SHUTDOWN_WAIT};
pub use scan::StdScanner;
pub use workers::{Workers, MAX_IN_FLIGHT};

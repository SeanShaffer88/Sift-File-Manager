//! Carrying out the effects that need nothing but a [`Scanner`].
//!
//! Listing a directory and re-ordering a listing are pure once the scanner is
//! given, so the logic lives here, once, and is run from three places: a worker
//! thread in the real application, the `--dump` path of the binary, and the tests
//! (with an in-memory scanner). The effects that need an operating system — the
//! shell, the clipboard, quitting — are handed back for the platform layer.

use crate::ports::{Cancel, Scanner};
use crate::state::{Effect, Event};
use crate::view::{compute_order, Model};

/// Perform `effect` if it is one of the computational ones, yielding the event to
/// feed back into the application. Anything else is returned untouched.
pub fn perform(effect: Effect, scanner: &dyn Scanner, cancel: &Cancel) -> Result<Event, Effect> {
    match effect {
        Effect::Load { generation, dir, meta, now_ms, sort, filter, show_hidden } => {
            let result = scanner
                .scan(&dir, cancel)
                .map(|listing| Box::new(Model::build_filtered(listing, &meta, now_ms, sort, &filter, show_hidden)));
            Ok(Event::Loaded { generation, dir, result })
        }
        Effect::Reorder { generation, data, sort, filter, show_hidden } => {
            let (order, listed) = compute_order(&data, sort, &filter, show_hidden);
            Ok(Event::Reordered { generation, order, listed, sort, filter, show_hidden })
        }
        other => Err(other),
    }
}

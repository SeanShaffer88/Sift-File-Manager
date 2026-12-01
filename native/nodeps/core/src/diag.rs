//! A bounded, ordered record of what the application did.
//!
//! Every command, navigation, completed scan and failure is appended here with the
//! time it happened. It is how "what did it just do?" gets an answer without a
//! debugger, and — because the core is deterministic — how a test asserts on the
//! sequence of things that happened rather than only on where they ended up.

use std::collections::VecDeque;

/// One recorded event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Position in the whole history, starting at 1. Gaps never occur; when old
    /// records are dropped the numbers of the remaining ones do not change.
    pub seq: u64,
    pub at_ms: i64,
    /// A short stable tag: `command`, `navigate`, `loaded`, `error`, …
    pub kind: &'static str,
    pub detail: String,
    /// The record as one line of text, built once here so that showing the log
    /// formats nothing per frame.
    pub line: String,
}

#[derive(Debug, Clone)]
pub struct Log {
    records: VecDeque<Record>,
    capacity: usize,
    seq: u64,
}

impl Log {
    pub fn new(capacity: usize) -> Log {
        let capacity = capacity.max(1);
        Log { records: VecDeque::with_capacity(capacity), capacity, seq: 0 }
    }

    pub fn push(&mut self, at_ms: i64, kind: &'static str, detail: impl Into<String>) {
        if self.records.len() == self.capacity {
            self.records.pop_front();
        }
        self.seq += 1;
        let detail = detail.into();
        let line = format!("{:>4}  {kind:<9} {detail}", self.seq);
        self.records.push_back(Record { seq: self.seq, at_ms, kind, detail, line });
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Record> {
        self.records.iter()
    }

    /// The most recent record of a given kind.
    pub fn last_of(&self, kind: &str) -> Option<&Record> {
        self.records.iter().rev().find(|r| r.kind == kind)
    }

    /// The kinds of every record held, oldest first — the shape tests assert on.
    pub fn kinds(&self) -> Vec<&'static str> {
        self.records.iter().map(|r| r.kind).collect()
    }
}

impl Default for Log {
    fn default() -> Log {
        Log::new(256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_are_numbered_in_order_and_old_ones_fall_off_the_front() {
        let mut log = Log::new(3);
        for (i, kind) in ["a", "b", "c", "d"].into_iter().enumerate() {
            log.push(i as i64, kind, format!("event {i}"));
        }
        assert_eq!(log.len(), 3);
        assert_eq!(log.kinds(), vec!["b", "c", "d"]);
        let seqs: Vec<u64> = log.iter().map(|r| r.seq).collect();
        assert_eq!(seqs, vec![2, 3, 4], "sequence numbers survive eviction");
        assert_eq!(log.last_of("c").map(|r| r.detail.as_str()), Some("event 2"));
        assert_eq!(log.last_of("a"), None);
        assert_eq!(log.last_of("d").map(|r| r.line.as_str()), Some("   4  d         event 3"));
    }

    #[test]
    fn a_zero_capacity_log_still_holds_the_latest_record() {
        let mut log = Log::new(0);
        assert!(log.is_empty());
        log.push(1, "x", "one");
        log.push(2, "y", "two");
        assert_eq!(log.kinds(), vec!["y"]);
    }
}

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use crossbeam_channel::Sender;

/// Streams directory entries as they arrive. The caller receives batches, never
/// a fully materialised vector, so a slow network share cannot hold the UI.
pub struct Scanner {
    cancel: AtomicBool,
    batch: usize,
}

impl Scanner {
    pub fn new(batch: usize) -> Self {
        Self { cancel: AtomicBool::new(false), batch }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn walk(&self, root: &Path, tx: Sender<Batch>) -> std::io::Result<()> {
        let mut buf: Vec<Entry> = Vec::with_capacity(self.batch);
        for entry in std::fs::read_dir(root)? {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let entry = entry?;
            let meta = entry.metadata()?;
            buf.push(Entry::from(meta));
            if buf.len() == self.batch {
                tx.send(Batch::drain(&mut buf)).ok();
            }
        }
        if !buf.is_empty() {
            tx.send(Batch::drain(&mut buf)).ok();
        }
        Ok(())
    }
}

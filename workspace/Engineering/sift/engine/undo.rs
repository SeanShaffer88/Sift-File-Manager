//! Transactional undo with guards.
pub struct Step {
    pub kind: StepKind,
    pub payload: Payload,
    pub guard: Option<Guard>,
}

pub enum StepKind {
    Remove,
    MoveBack,
    RenameBack,
    Rmdir,
    Restore,
}

impl Guard {
    /// Refuse the reversal if the world moved on underneath us.
    pub fn check(&self) -> Result<(), Blocked> {
        let now = fingerprint(&self.path)?;
        if self.require_empty && !is_empty_dir(&self.path)? {
            return Err(Blocked::NotEmpty(self.path.clone()));
        }
        if now.mtime != self.expect.mtime || now.size != self.expect.size {
            return Err(Blocked::Modified(self.path.clone()));
        }
        Ok(())
    }
}

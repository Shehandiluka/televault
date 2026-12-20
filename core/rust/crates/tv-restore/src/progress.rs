use std::collections::HashSet;
use tv_core::{JobId, Result};
use tv_queue::{Db, RestoreStatus};

/// Durable record of which chunks are already written to the temp file.
pub trait RestoreProgress {
    fn done_indices(&mut self) -> Result<HashSet<u64>>;
    fn mark_done(&mut self, index: u64) -> Result<()>;
    fn reset(&mut self) -> Result<()>;
    fn verifying(&mut self) -> Result<()> {
        Ok(())
    }
}

/// Non-durable progress (disaster recovery without a database): an
/// interrupted restore starts again from the first chunk.
#[derive(Default)]
pub struct MemoryProgress(pub HashSet<u64>);

impl RestoreProgress for MemoryProgress {
    fn done_indices(&mut self) -> Result<HashSet<u64>> {
        Ok(self.0.clone())
    }
    fn mark_done(&mut self, i: u64) -> Result<()> {
        self.0.insert(i);
        Ok(())
    }
    fn reset(&mut self) -> Result<()> {
        self.0.clear();
        Ok(())
    }
}

/// Progress stored in `restore_chunks` (survives crashes and reboots).
pub struct DbProgress<'a> {
    pub db: &'a mut Db,
    pub job: JobId,
}

impl RestoreProgress for DbProgress<'_> {
    fn done_indices(&mut self) -> Result<HashSet<u64>> {
        self.db.restore_done_indices(&self.job)
    }
    fn mark_done(&mut self, i: u64) -> Result<()> {
        self.db.mark_restore_chunk(&self.job, i)
    }
    fn reset(&mut self) -> Result<()> {
        self.db.reset_restore_chunks(&self.job)
    }
    fn verifying(&mut self) -> Result<()> {
        self.db
            .transition_restore_job(&self.job, RestoreStatus::Verifying, None)
    }
}

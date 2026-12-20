//! SQLite persistence for TeleVault (docs/DATABASE_SCHEMA.md).
//!
//! * WAL journal, `synchronous=FULL`, foreign keys ON, busy timeout.
//! * Versioned migrations with rollback scripts, embedded at compile time.
//! * Every job state change goes through [`Db::transition_backup_job`] /
//!   [`Db::transition_restore_job`], which validate the transition against
//!   the state machine and write the new state plus a `job_events` row in one
//!   transaction.

mod catalog;
mod jobs;
mod migrate;
pub mod state;

use rusqlite::Connection;
use std::path::Path;
use tv_core::{Error, Result};

pub use catalog::*;
pub use jobs::*;
pub use migrate::{Migration, MIGRATIONS};
pub use state::{JobStatus, RestoreStatus};

pub struct Db {
    pub(crate) conn: Connection,
}

pub(crate) fn dberr(e: rusqlite::Error) -> Error {
    Error::db(e)
}

impl Db {
    /// Open (or create) the database and apply pending migrations.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).map_err(dberr)?;
        Self::configure(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::configure(Connection::open_in_memory().map_err(dberr)?)
    }

    fn configure(conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(10))
            .map_err(dberr)?;
        // journal_mode returns a row; use query_row.
        let mode: String = conn
            .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
            .map_err(dberr)?;
        if mode != "wal" && mode != "memory" {
            return Err(Error::Db(format!("could not enable WAL (got {mode})")));
        }
        conn.execute_batch("PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")
            .map_err(dberr)?;
        let mut db = Db { conn };
        db.migrate_up()?;
        Ok(db)
    }

    /// `PRAGMA integrity_check` — used by diagnostics and recovery tests.
    pub fn integrity_check(&self) -> Result<bool> {
        let s: String = self
            .conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(dberr)?;
        Ok(s == "ok")
    }

    /// Raw connection access for tests and diagnostics.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}

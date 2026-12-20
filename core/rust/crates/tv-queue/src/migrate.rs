use rusqlite::params;
use tv_core::{Error, Result};

use crate::{dberr, Db};

pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub up: &'static str,
    pub down: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "initial",
    up: include_str!("../../../../../database/migrations/0001_initial.up.sql"),
    down: include_str!("../../../../../database/migrations/0001_initial.down.sql"),
}];

impl Db {
    fn ensure_migrations_table(&self) -> Result<()> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_migrations (
                    version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)",
            )
            .map_err(dberr)
    }

    pub fn schema_version(&self) -> Result<i64> {
        self.ensure_migrations_table()?;
        self.conn
            .query_row(
                "SELECT COALESCE(MAX(version),0) FROM schema_migrations",
                [],
                |r| r.get(0),
            )
            .map_err(dberr)
    }

    /// Apply all pending migrations, each in its own transaction.
    pub fn migrate_up(&mut self) -> Result<()> {
        let current = self.schema_version()?;
        let latest = MIGRATIONS.last().map(|m| m.version).unwrap_or(0);
        if current > latest {
            return Err(Error::Db(format!(
                "database schema v{current} is newer than this build (v{latest}); refusing to touch it"
            )));
        }
        for m in MIGRATIONS.iter().filter(|m| m.version > current) {
            let tx = self.conn.transaction().map_err(dberr)?;
            tx.execute_batch(m.up).map_err(dberr)?;
            tx.execute(
                "INSERT INTO schema_migrations(version,name,applied_at) VALUES (?1,?2,?3)",
                params![m.version, m.name, tv_core::time::now_rfc3339()],
            )
            .map_err(dberr)?;
            tx.commit().map_err(dberr)?;
        }
        Ok(())
    }

    /// Roll back to `target` version (exclusive of later migrations).
    pub fn migrate_down_to(&mut self, target: i64) -> Result<()> {
        let current = self.schema_version()?;
        for m in MIGRATIONS
            .iter()
            .rev()
            .filter(|m| m.version > target && m.version <= current)
        {
            let tx = self.conn.transaction().map_err(dberr)?;
            tx.execute_batch(m.down).map_err(dberr)?;
            tx.execute(
                "DELETE FROM schema_migrations WHERE version=?1",
                params![m.version],
            )
            .map_err(dberr)?;
            tx.commit().map_err(dberr)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::Db;

    fn tables(db: &Db) -> Vec<String> {
        let mut st = db
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    }

    #[test]
    fn migrate_up_down_up() {
        let d = tempfile::tempdir().unwrap();
        let mut db = Db::open(&d.path().join("t.db")).unwrap();
        assert_eq!(db.schema_version().unwrap(), 1);
        let t1 = tables(&db);
        assert!(t1.contains(&"backup_jobs".to_string()) && t1.contains(&"chunks".to_string()));
        db.migrate_down_to(0).unwrap();
        assert_eq!(db.schema_version().unwrap(), 0);
        assert!(tables(&db)
            .iter()
            .all(|t| t == "schema_migrations" || t == "sqlite_sequence"));
        db.migrate_up().unwrap();
        assert_eq!(tables(&db), t1);
        assert!(db.integrity_check().unwrap());
    }

    #[test]
    fn reopen_is_idempotent_and_wal_enabled() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.db");
        drop(Db::open(&p).unwrap());
        let db = Db::open(&p).unwrap();
        let mode: String = db
            .conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let fk: i64 = db
            .conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
    }

    #[test]
    fn refuses_newer_schema() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.db");
        let db = Db::open(&p).unwrap();
        db.conn
            .execute(
                "INSERT INTO schema_migrations VALUES (999,'future','x')",
                [],
            )
            .unwrap();
        drop(db);
        assert!(Db::open(&p).is_err());
    }
}

//! SQLite persistence for compact blocks and optional Orchard witness rows (Nozy prove shape).
//!
//! ## `sync_meta` keys written by compact sync (`zeaking::lwd::sync`)
//!
//! | Key | Meaning |
//! |-----|---------|
//! | `last_compact_progress` | Highest compact height successfully written this run / last persisted chunk (for resume UX). |
//! | `last_sync_end` | Inclusive end height of last **completed** `sync_compact_range` call (best-effort). |
//! | `last_sync_requested_start` / `last_sync_requested_end` | Requested range bounds for the in-flight / last attempt. |

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{ZeakingError, ZeakingResult};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sync_meta (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS compact_blocks (
    height INTEGER PRIMARY KEY NOT NULL,
    block_hash BLOB,
    data BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS orchard_witness (
    cmx_hex TEXT PRIMARY KEY NOT NULL,
    anchor_hex TEXT NOT NULL,
    position INTEGER NOT NULL,
    auth_path_json TEXT NOT NULL,
    block_height INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
"#;

/// Thread-safe SQLite store for compact blocks (and witness ingest for spends).
pub struct LwdCompactStore {
    conn: Mutex<Connection>,
    path: std::path::PathBuf,
}

impl LwdCompactStore {
    pub fn open(path: &Path) -> ZeakingResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                ZeakingError::Storage(format!(
                    "create {} for compact cache: {e}",
                    parent.display()
                ))
            })?;
        }
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
            | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
            | rusqlite::OpenFlags::SQLITE_OPEN_FULL_MUTEX;
        let conn = Connection::open_with_flags(path, flags)
            .map_err(|e| ZeakingError::Storage(format!("sqlite open {}: {e}", path.display())))?;
        conn.execute_batch(SCHEMA)
            .map_err(|e| ZeakingError::Storage(format!("sqlite schema {}: {e}", path.display())))?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn put_compact_block(
        &self,
        height: u64,
        block_hash: Option<&[u8]>,
        data: &[u8],
    ) -> ZeakingResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO compact_blocks (height, block_hash, data) VALUES (?1, ?2, ?3)
             ON CONFLICT(height) DO UPDATE SET block_hash = excluded.block_hash, data = excluded.data",
            params![height as i64, block_hash, data],
        )
        .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn max_compact_height(&self) -> ZeakingResult<Option<u64>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let v: Option<i64> = conn
            .query_row("SELECT MAX(height) FROM compact_blocks", [], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        Ok(v.map(|h| h as u64))
    }

    /// First height in `start..=end` that is not stored, if any.
    pub fn first_missing_height(&self, start: u64, end: u64) -> ZeakingResult<Option<u64>> {
        if start > end {
            return Ok(None);
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let has_start: Option<i64> = conn
            .query_row(
                "SELECT height FROM compact_blocks WHERE height = ?1",
                params![start as i64],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        if has_start.is_none() {
            return Ok(Some(start));
        }
        let gap: Option<i64> = conn
            .query_row(
                "SELECT a.height + 1 FROM compact_blocks a
                 LEFT JOIN compact_blocks b ON b.height = a.height + 1
                 WHERE a.height >= ?1 AND a.height < ?2 AND b.height IS NULL
                 ORDER BY a.height LIMIT 1",
                params![start as i64, end as i64],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        Ok(gap.map(|h| h as u64).filter(|h| *h <= end))
    }

    pub fn min_compact_height(&self) -> ZeakingResult<Option<u64>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let v: Option<i64> = conn
            .query_row("SELECT MIN(height) FROM compact_blocks", [], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        Ok(v.map(|h| h as u64))
    }

    /// Remove compact rows (and witness rows) above `tip`. Returns rows deleted from `compact_blocks`.
    /// Use when the cache contains heights from a prior network/backend that exceed the current LWD tip.
    pub fn prune_compact_blocks_above(&self, tip: u64) -> ZeakingResult<u64> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let deleted = conn
            .execute(
                "DELETE FROM compact_blocks WHERE height > ?1",
                params![tip as i64],
            )
            .map_err(|e| ZeakingError::Storage(e.to_string()))? as u64;
        let _ = conn.execute(
            "DELETE FROM orchard_witness WHERE block_height > ?1",
            params![tip as i64],
        );
        drop(conn);
        self.reconcile_sync_meta_after_prune(tip)?;
        Ok(deleted)
    }

    fn reconcile_sync_meta_after_prune(&self, tip: u64) -> ZeakingResult<()> {
        let progress = self.max_compact_height()?.map(|m| m.min(tip)).unwrap_or(0);
        for key in [
            "last_compact_progress",
            "last_sync_end",
            "last_sync_requested_end",
        ] {
            if let Some(raw) = self.get_meta(key)? {
                if let Ok(h) = raw.trim().parse::<u64>() {
                    if h > tip {
                        self.set_meta(key, &progress.to_string())?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn get_compact_block(&self, height: u64) -> ZeakingResult<Option<Vec<u8>>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let row: Option<Vec<u8>> = conn
            .query_row(
                "SELECT data FROM compact_blocks WHERE height = ?1",
                params![height as i64],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        Ok(row)
    }

    /// Iterate stored compact blocks in `[start, end]` inclusive, ascending by height.
    pub fn for_each_compact_block_range<F>(
        &self,
        start: u64,
        end: u64,
        mut f: F,
    ) -> ZeakingResult<()>
    where
        F: FnMut(u64, &[u8]) -> ZeakingResult<()>,
    {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT height, data FROM compact_blocks
                 WHERE height >= ?1 AND height <= ?2
                 ORDER BY height ASC",
            )
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![start as i64, end as i64], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        for row in rows {
            let (height, data) = row.map_err(|e| ZeakingError::Storage(e.to_string()))?;
            f(height, &data)?;
        }
        Ok(())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> ZeakingResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO sync_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> ZeakingResult<Option<String>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        let v: Option<String> = conn
            .query_row(
                "SELECT value FROM sync_meta WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| ZeakingError::Storage(e.to_string()))?;
        Ok(v)
    }
}

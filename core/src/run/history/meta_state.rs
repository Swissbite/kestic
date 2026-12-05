// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which metadata snapshot was last written per backup and destination (`meta_state`).

use super::{HistoryError, RunHistory};
use crate::model::{BackupId, DestinationId};
use rusqlite::params;
use time::OffsetDateTime;

/// The metadata snapshot last written for a backup to a destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaStateRow {
    pub backup_id: BackupId,
    pub destination_id: DestinationId,
    /// [`crate::meta_snapshot::meta_fingerprint`] of what was written.
    pub written_sha256: String,
    pub written_at: OffsetDateTime,
}

impl RunHistory {
    /// Every stored row.
    pub fn meta_states(&self) -> Result<Vec<MetaStateRow>, HistoryError> {
        let mut stmt = self.conn.prepare(
            "SELECT backup_id, destination_id, written_sha256, written_at_unix FROM meta_state",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (backup, dest, sha, at) = row?;
            // A row whose IDs no longer parse names nothing Kestic can write to.
            let (Ok(backup_id), Ok(destination_id)) =
                (BackupId::parse(&backup), DestinationId::parse(&dest))
            else {
                continue;
            };
            out.push(MetaStateRow {
                backup_id,
                destination_id,
                written_sha256: sha,
                written_at: OffsetDateTime::from_unix_timestamp(at)
                    .unwrap_or(OffsetDateTime::UNIX_EPOCH),
            });
        }
        Ok(out)
    }

    /// Records that `row` was written, replacing the row of the same backup and destination.
    pub fn set_meta_state(&self, row: &MetaStateRow) -> Result<(), HistoryError> {
        self.conn.execute(
            "INSERT INTO meta_state (backup_id, destination_id, written_sha256, written_at_unix)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(backup_id, destination_id) DO UPDATE SET
                written_sha256 = excluded.written_sha256,
                written_at_unix = excluded.written_at_unix",
            params![
                row.backup_id.as_str(),
                row.destination_id.as_str(),
                row.written_sha256,
                row.written_at.unix_timestamp()
            ],
        )?;
        Ok(())
    }

    /// Forgets the row of `backup_id` on `destination_id`, so its metadata snapshot is due.
    pub fn delete_meta_state(
        &self,
        backup_id: &BackupId,
        destination_id: &DestinationId,
    ) -> Result<(), HistoryError> {
        self.conn.execute(
            "DELETE FROM meta_state WHERE backup_id = ?1 AND destination_id = ?2",
            params![backup_id.as_str(), destination_id.as_str()],
        )?;
        Ok(())
    }

    /// Forgets every row of `backup_id`.
    pub fn delete_meta_states_of_backup(&self, backup_id: &BackupId) -> Result<(), HistoryError> {
        self.conn.execute(
            "DELETE FROM meta_state WHERE backup_id = ?1",
            params![backup_id.as_str()],
        )?;
        Ok(())
    }
}

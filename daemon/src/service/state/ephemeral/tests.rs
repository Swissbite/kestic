// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::restic::CancelHandle;
use time::macros::datetime;

/// AC-M7-511-7 (a): `EphemeralWorkflows` handles queue deduplication/removal, snapshot query
/// limits, and pending restore extraction without touching `RemovalGrant` unforgeability.
#[test]
fn ac_511_7_ephemeral_workflows_queue_and_queries() {
    let mut eph = EphemeralWorkflows::new(QueryLimits::default());
    let b1 = BackupId::generate().expect("b1");
    let b2 = BackupId::generate().expect("b2");

    eph.enqueue_backup(b1.clone());
    eph.enqueue_backup(b1.clone());
    eph.enqueue_backup(b2.clone());
    assert_eq!(eph.queued_backups.len(), 2);

    eph.remove_queued_backup(&b1);
    assert_eq!(eph.queued_backups.len(), 1);
    assert_eq!(eph.queued_backups.front(), Some(&b2));

    let now = datetime!(2026-12-01 10:00 UTC);
    let cancel = CancelHandle::new();
    eph.snapshot_queries.register("q1".to_string(), cancel, now);
    assert!(eph.snapshot_queries.peek("q1").is_some());
    assert!(
        eph.take_pending_restore(&RunId::generate().expect("rid"))
            .is_none()
    );
}

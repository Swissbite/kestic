// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Keeps the daemon's memory out of core dumps and away from other processes: the recovery
//! passphrase and new passwords pass through it during a key flow.

use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};

/// Marks the process as not dumpable (no core dump; other processes of the user can neither
/// `ptrace` it nor read its `/proc` files) and sets the core-dump limit to 0. Programs it starts
/// become dumpable again when they `exec`.
pub fn harden_process() -> std::io::Result<()> {
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    Ok(())
}

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Helper rig for offscreen GUI smoke suites (`m1_gui_smoke`, `m2_gui_smoke`,
//! `m6_qt_animation_race_gui_smoke`) that run `kestic_core` backup setup before launching the
//! daemon and GUI.

use std::path::{Path, PathBuf};

pub use kestic_test_support::restic_rig::{
    ResticRig, execute_backup, restic_cache_dir, write_secret_get_helper,
};

/// Wrapped latest restic binary with `HOME`/`XDG_*` isolated under `CARGO_TARGET_TMPDIR`.
pub fn latest_restic() -> PathBuf {
    kestic_test_support::restic_rig::latest_restic(Path::new(env!("CARGO_TARGET_TMPDIR")))
}

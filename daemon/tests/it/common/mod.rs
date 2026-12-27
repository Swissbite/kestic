// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared integration test harness for `daemon/tests/it/`, organized by domain.

pub mod daemon_rig;
pub mod fakes;
pub mod fixtures;
pub mod isolation;
pub mod restic_spy;
pub mod restore_fixture;
pub mod state_wait;

pub use daemon_rig::{
    DAEMON_READY_TIMEOUT, connect_default_client, sandbox_run_config, stop_daemon,
};
pub use fakes::{
    CapturedNotification, NotificationCapture, TrayMenuEntry, click_dbusmenu_item,
    fetch_dbusmenu_items, invoke_notification_action, read_sni_string_prop, read_sni_tooltip,
    start_fake_notifications, start_fake_sni_watcher, wait_for_sni_service,
    wait_for_sni_service_at,
};
pub use isolation::{
    ResticRig, SYSTEM_PROGRAMS_DIR, TempResticEnv, TestSecretStore, VersionDependent,
    execute_backup, find_kestic_binary, isolated_secret_store, latest_restic, restic_binaries_all,
    restic_binaries_latest, restic_cache_dir, run_isolated_test, run_isolated_test_planted,
    run_isolated_test_with_keyring, run_isolated_test_with_system_programs,
};
pub use state_wait::{
    CapturedKesticSignal, KesticSignalCollector, wait_for_bus_name_released, wait_for_file,
};

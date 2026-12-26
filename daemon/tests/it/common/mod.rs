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
    execute_backup, find_kestic_binary, isolated_kestic_helper, isolated_secret_store,
    latest_restic, output_within, restic_binaries_all, restic_binaries_latest, restic_cache_dir,
    run_isolated_test, run_isolated_test_planted, run_isolated_test_with_keyring,
    run_isolated_test_with_system_programs,
};
pub use state_wait::{
    CapturedKesticSignal, KesticSignalCollector, wait_for_bus_name_released, wait_for_file,
};

// Temporary transition re-exports for legacy module paths (removed in Wave 5).
pub mod m3 {
    pub use super::daemon_rig::{
        DaemonRig as M3Rig, TestDaemon as M3Daemon, TestDaemonOpts as M3DaemonOpts, TickClock,
        daemon_paths, settle, spawn_test_daemon as spawn_m3_daemon,
    };
    pub use super::fakes::{
        DesktopFakes, FakeSetup, LockableSecretStore, StdFakes, notifications_for,
        wait_for_notifications,
    };
    pub use super::fixtures::{
        LocalBackupFixture, add_folder_backup, add_local_backup, add_local_destination,
        connect_local_repo, connect_rest_repo, seed_local_destination,
        write_incompressible_dataset,
    };
    pub use super::isolation::{
        ResticVariant, latest_variant, restic_variants_all, restic_variants_latest,
    };
    pub use super::restic_spy::{
        KillOnDrop, ResticWrapper, hold_repo_lock, restic_cmd, restic_repo_cmd, send_signal,
    };
    pub use super::state_wait::{
        assert_dbus_error_name, backup_summary, count_runs, dbus_error_kind, dest_summary,
        executed_runs, no_run_conditions, runtime_state, wait_for_backoff_attempt,
        wait_for_run_finished, wait_for_state, wait_run_status,
    };
}

pub mod m4 {
    pub use super::fixtures::{
        BIG_TREE_MATCHES, BIG_TREE_OTHER_CASE, RawSnapshot, VariantFixture, backup_dir,
        backup_stdin, big_page, for_each_variant_with, for_variants_with, restic_data_added,
        restic_find_paths, restic_ls_nodes, small_tree, snapshot_username, wait_query, write_file,
        write_snapshot,
    };
}

pub mod m4_restore {
    pub use super::restore_fixture::{
        RestoreFixture, for_each_tagged_variant, for_each_variant, for_variants, set_mtime,
        tree_contents, tree_state,
    };
}

pub mod rigs {
    pub use super::daemon_rig::{
        DEFAULT_RIG_TIME, GuiSmokeRig, start_gui_rig, start_gui_rig_with, start_on_request_rig,
    };
}

pub mod key_flow {
    pub use super::restic_spy::{key_flow_code, logging_restic};
}

pub mod revision {
    pub use super::state_wait::{UpdateNow, backup_revision, destination_revision};
}

pub mod sftp {
    pub use super::fixtures::{
        SftpDaemonRig, sftp_destination, trust_sftp_host_key, trust_sftp_host_key_if_unknown,
    };
}

pub mod release {
    pub use super::fixtures::{serve, trust};
}

pub mod po_translator {
    pub use super::fixtures::set_daemon_language;
}

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The single mapping from language-independent codes ([`crate::codes`]) to English msgids
//! (`docs/spec/dbus-api.md`).
//!
//! `core` never translates: it returns a [`Message`] (msgid + `%1`… arguments). The daemon (tray,
//! notifications, run history) and the GUI translate it with their own i18n in their own
//! language, both from `po/de/kestic.po`. Every msgid is wrapped in [`i18n_noop`] so
//! `xgettext --keyword=i18n_noop:1` extracts it.

mod errors;
mod restore_and_kit;
mod schedule;
mod service;
mod status;
mod types;

pub use errors::{
    BACKUP_FAILED, MAINTENANCE_FAILED, REST_ADDRESS_WITH_LOGIN, SFTP_PATH_WITH_PARENT,
    credentials_not_entered_message, other_repository_message, sftp_not_writable_message,
};
pub use restore_and_kit::{
    KIT_ACCESS_KEYS, KIT_ACCESS_LOGIN, KIT_ACCESS_SSH_KEY, KIT_ACCESS_VARIABLES, KIT_ADDRESS,
    KIT_DRIVE_SAVED, KIT_DRIVE_SAVED_IN_SOURCE, KIT_DRIVE_UNAVAILABLE, KIT_FILE_EXISTS,
    KIT_FILE_FAILED, KIT_FILE_IN_SOURCE, KIT_FILE_READ_BACK_FAILED, KIT_FILE_READ_BACK_MISMATCH,
    KIT_FILE_READ_BACK_NOT_FILE, KIT_FILE_SOURCES_UNKNOWN, KIT_PASSPHRASE, KIT_PLAIN_TEXT,
    KIT_TEXT_EMPTY, KIT_TITLE, KIT_USAGE, nothing_restored_message, restored_message,
};
pub use schedule::{
    NearDay, completed_message, dns_failed_message, last_success_message, near_day_message,
    near_day_time_message, next_backup_message, relative_time_message, unmet_conditions_message,
};
pub use service::{
    KIT_BLOCK_PASSWORD_REJECTED, KIT_BLOCK_SECRET_STORE_LOCKED, KIT_BLOCK_UNREACHABLE,
    PASSWORD_TOO_LONG, ResticStatusParams, connection_test_text,
};
pub use status::{
    ActiveRunInfo, Label, OverallCounts, active_run_message, all_backed_up_message,
    deleted_destination_message, error_count_message, interrupted_by_sleep_message,
    interrupted_by_stop_message, maintaining_message, maintenance_running_message,
    not_backed_up_message, overall_headline, overall_subtitle, pause_message,
    schedules_paused_message,
};
pub use types::{
    Message, MessageArg, PERCENT_PATTERN, PluralForm, UiText, english_percent, i18n_noop,
    rounded_percent, substitute_placeholders,
};

#[cfg(test)]
mod tests;

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop notifications over `org.freedesktop.Notifications` via `notify-rust`
//! with `desktop-entry` and `kestic.notifyrc` event hints.

use notify_rust::{Hint, Notification, Timeout, Urgency};

/// Application desktop-entry identifier matching `net.daester.Kestic.desktop`.
pub const KESTIC_DESKTOP_ENTRY: &str = "net.daester.Kestic";

/// Event names defined in `packaging/kestic.notifyrc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KesticEvent {
    BackupFailed,
    BackupWarning,
    BackupOverdue,
    MaintenanceFailed,
    ResticUpdateAvailable,
    ManualRunBlocked,
    RestoreFinished,
    /// A restore that ended with an error; same notifyrc event as [`Self::RestoreFinished`].
    RestoreFailed,
    /// The one-time hint on the first close of the window that backups go on.
    CloseHint,
}

/// How long a notification stays on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifetime {
    /// Goes away when the notification server decides.
    Transient,
    /// Stays until the user closes it: errors and overdue backups need an answer.
    Persistent,
}

impl KesticEvent {
    /// Event section name in `kestic.notifyrc` (`[Event/<name>]`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BackupFailed => "BackupFailed",
            Self::BackupWarning => "BackupWarning",
            Self::BackupOverdue => "BackupOverdue",
            Self::MaintenanceFailed => "MaintenanceFailed",
            Self::ResticUpdateAvailable => "ResticUpdateAvailable",
            Self::ManualRunBlocked => "ManualRunBlocked",
            Self::RestoreFinished | Self::RestoreFailed => "RestoreFinished",
            Self::CloseHint => "CloseHint",
        }
    }

    /// Errors and overdue backups stay until the user closes them; everything else expires.
    pub fn lifetime(self) -> Lifetime {
        match self {
            Self::BackupFailed
            | Self::BackupOverdue
            | Self::MaintenanceFailed
            | Self::RestoreFailed => Lifetime::Persistent,
            Self::BackupWarning
            | Self::ResticUpdateAvailable
            | Self::ManualRunBlocked
            | Self::RestoreFinished
            | Self::CloseHint => Lifetime::Transient,
        }
    }
}

fn notification_service_available() -> bool {
    zbus::block_on(async {
        let Ok(conn) = zbus::Connection::session().await else {
            return false;
        };
        let Ok(proxy) = zbus::fdo::DBusProxy::new(&conn).await else {
            return false;
        };
        let Ok(bus_name) = zbus::names::BusName::try_from("org.freedesktop.Notifications") else {
            return false;
        };
        if proxy.name_has_owner(bus_name).await.unwrap_or(false) {
            return true;
        }
        proxy.list_activatable_names().await.is_ok_and(|names| {
            names
                .iter()
                .any(|n| n.as_str() == "org.freedesktop.Notifications")
        })
    })
}

/// Checks whether desktop notifications for `event` are enabled in [`NotificationSettings`].
pub fn is_event_enabled(
    settings: &kestic_core::model::NotificationSettings,
    event: KesticEvent,
) -> bool {
    match event {
        KesticEvent::BackupFailed => settings.on_error,
        KesticEvent::BackupWarning => settings.on_warning,
        KesticEvent::BackupOverdue => settings.on_overdue,
        KesticEvent::MaintenanceFailed => settings.on_maintenance_failed,
        KesticEvent::ResticUpdateAvailable => settings.on_restic_update,
        KesticEvent::ManualRunBlocked
        | KesticEvent::RestoreFinished
        | KesticEvent::RestoreFailed
        | KesticEvent::CloseHint => true,
    }
}

/// Sends a notification only when enabled in [`NotificationSettings`].
pub fn send_configured_notification(
    settings: &kestic_core::model::NotificationSettings,
    event: KesticEvent,
    summary: &str,
    body: &str,
) -> notify_rust::error::Result<u32> {
    if !is_event_enabled(settings, event) {
        return Ok(0);
    }
    send_event_notification(event, summary, body)
}

/// Sends a notification via `org.freedesktop.Notifications` using `notify-rust`
/// with `desktop-entry`, `x-kde-eventId`, `Urgency::Normal` and the event's [`Lifetime`].
pub fn send_event_notification(
    event: KesticEvent,
    summary: &str,
    body: &str,
) -> notify_rust::error::Result<u32> {
    if !notification_service_available() {
        return Ok(0);
    }
    let handle = event_notification(event, summary, body).show()?;
    Ok(handle.id())
}

fn event_notification(event: KesticEvent, summary: &str, body: &str) -> Notification {
    let mut notification = Notification::new();
    notification
        .appname("Kestic")
        .summary(summary)
        .body(body)
        .icon("kestic")
        .urgency(Urgency::Normal)
        .hint(Hint::DesktopEntry(KESTIC_DESKTOP_ENTRY.to_string()))
        .hint(Hint::Custom(
            "x-kde-eventId".to_string(),
            event.as_str().to_string(),
        ));
    match event.lifetime() {
        Lifetime::Persistent => notification
            .hint(Hint::Resident(true))
            .timeout(Timeout::Never),
        Lifetime::Transient => notification.timeout(Timeout::Default),
    };
    notification
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_resident(n: &Notification) -> bool {
        n.hints.contains(&Hint::Resident(true))
    }

    /// AC-M6-25-2: a failed maintenance and a failed restore are errors, so (a) urgency
    /// `Normal` and (b) they stay (`resident`, no expiry); (c) a finished restore expires.
    #[test]
    fn ac_m6_25_2_maintenance_and_restore_errors_stay_finished_restore_expires() {
        for event in [KesticEvent::MaintenanceFailed, KesticEvent::RestoreFailed] {
            let n = event_notification(event, "s", "b");
            assert!(
                n.hints.contains(&Hint::Urgency(Urgency::Normal)),
                "(a) {event:?}: urgency Normal"
            );
            assert!(is_resident(&n), "(b) {event:?}: resident");
            assert_eq!(n.timeout, Timeout::Never, "(b) {event:?}: no expiry");
        }
        let finished = event_notification(KesticEvent::RestoreFinished, "s", "b");
        assert!(
            !is_resident(&finished),
            "(c) finished restore: not resident"
        );
        assert_eq!(
            finished.timeout,
            Timeout::Default,
            "(c) finished restore: server default expiry"
        );
    }

    /// AC-M6-25-2: errors and overdue backups stay; warnings, updates, refused manual starts
    /// and finished restores expire.
    #[test]
    fn ac_m6_25_2_lifetime_of_every_event() {
        let expected = [
            (KesticEvent::BackupFailed, Lifetime::Persistent),
            (KesticEvent::BackupOverdue, Lifetime::Persistent),
            (KesticEvent::MaintenanceFailed, Lifetime::Persistent),
            (KesticEvent::RestoreFailed, Lifetime::Persistent),
            (KesticEvent::BackupWarning, Lifetime::Transient),
            (KesticEvent::ResticUpdateAvailable, Lifetime::Transient),
            (KesticEvent::ManualRunBlocked, Lifetime::Transient),
            (KesticEvent::RestoreFinished, Lifetime::Transient),
            (KesticEvent::CloseHint, Lifetime::Transient),
        ];
        for (event, lifetime) in expected {
            assert_eq!(event.lifetime(), lifetime, "{event:?}");
        }
    }

    /// A failed restore keeps the notifyrc event of a finished restore.
    #[test]
    fn restore_failed_uses_the_restore_finished_event() {
        assert_eq!(KesticEvent::RestoreFailed.as_str(), "RestoreFinished");
    }
}

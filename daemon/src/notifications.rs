// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop notifications over `org.freedesktop.Notifications` via `notify-rust`
//! with `desktop-entry` and `kestic.notifyrc` event hints.

use crate::i18n::tr;
use crate::monitors::StopSignal;
use crate::tray::TrayAction;
use kestic_core::restic::RecoveryAction;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::messages::Label;
use notify_rust::{Hint, Notification, Timeout, Urgency};
use std::collections::{HashMap, VecDeque};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::fdo::DBusProxy;
use zbus::names::BusName;
use zbus::{Connection, MessageStream, Variant, block_on};

/// Application desktop-entry identifier matching `net.daester.Kestic.desktop`.
pub const KESTIC_DESKTOP_ENTRY: &str = "net.daester.Kestic";

/// Event names defined in `packaging/kestic.notifyrc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KesticEvent {
    BackupFailed,
    BackupWarning,
    BackupOverdue,
    /// Calm reminder that a removable/USB destination has been disconnected for a while.
    UnpluggedReminder,
    MaintenanceFailed,
    ResticUpdateAvailable,
    ManualRunBlocked,
    RestoreFinished,
    /// A restore that ended with an error; same notifyrc event as [`Self::RestoreFinished`].
    RestoreFailed,
    /// A backup on a removable drive finished cleanly and the drive can be safely removed.
    RemovableBackupFinished,
    /// The one-time hint on the first close of the window that backups go on.
    CloseHint,
}

/// How long a notification stays on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifetime {
    /// Goes away when the notification server decides.
    Transient,
    /// Stays until the user closes it: errors and overdue backups need an answer.
    Persistent,
}

impl KesticEvent {
    /// Event section name in `kestic.notifyrc` (`[Event/<name>]`).
    fn as_str(self) -> &'static str {
        match self {
            Self::BackupFailed => "BackupFailed",
            Self::BackupWarning => "BackupWarning",
            Self::BackupOverdue | Self::UnpluggedReminder => "BackupOverdue",
            Self::MaintenanceFailed => "MaintenanceFailed",
            Self::ResticUpdateAvailable => "ResticUpdateAvailable",
            Self::ManualRunBlocked => "ManualRunBlocked",
            Self::RestoreFinished | Self::RestoreFailed => "RestoreFinished",
            Self::RemovableBackupFinished => "RemovableBackupFinished",
            Self::CloseHint => "CloseHint",
        }
    }

    /// Errors and overdue backups stay until the user closes them; everything else expires.
    fn lifetime(self) -> Lifetime {
        match self {
            Self::BackupFailed
            | Self::BackupOverdue
            | Self::MaintenanceFailed
            | Self::RestoreFailed => Lifetime::Persistent,
            Self::BackupWarning
            | Self::UnpluggedReminder
            | Self::ResticUpdateAvailable
            | Self::ManualRunBlocked
            | Self::RestoreFinished
            | Self::RemovableBackupFinished
            | Self::CloseHint => Lifetime::Transient,
        }
    }
}

const NOTIFICATIONS_NAME: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";

/// A button on a notification and what a click on it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotificationAction {
    /// «Details» of a run: opens its run detail.
    ShowRun(String),
    /// The action from the error table that fixes the run's error, carried out in its run detail.
    FixRun {
        run_id: String,
        action: RecoveryAction,
    },
    /// «Details» of a backup: opens its backup detail.
    ShowBackup(String),
    /// «Retry»: starts the backup.
    RetryBackup(String),
    /// «Safely Remove»: unmounts and ejects/powers off a removable destination.
    EjectDestination(String),
}

impl NotificationAction {
    /// The action key on the wire, which `ActionInvoked` names.
    fn key(&self) -> &'static str {
        match self {
            Self::ShowRun(_) | Self::ShowBackup(_) => "details",
            Self::FixRun { .. } => "fix",
            Self::RetryBackup(_) => "retry",
            Self::EjectDestination(_) => "eject",
        }
    }

    /// The button text in the daemon language.
    fn label(&self) -> String {
        match self {
            Self::ShowRun(_) | Self::ShowBackup(_) => tr(&Label::Details.message()),
            Self::FixRun { action, .. } => tr(&action.label_message()),
            Self::RetryBackup(_) => tr(&Label::Retry.message()),
            Self::EjectDestination(_) => tr(&Label::SafelyRemove.message()),
        }
    }

    /// What the daemon does when the button is clicked.
    fn tray_action(&self) -> TrayAction {
        match self {
            Self::ShowRun(run_id) => TrayAction::OpenRun {
                run_id: run_id.clone(),
                fix: false,
            },
            Self::FixRun { run_id, .. } => TrayAction::OpenRun {
                run_id: run_id.clone(),
                fix: true,
            },
            Self::ShowBackup(backup_id) => TrayAction::OpenBackup(backup_id.clone()),
            Self::RetryBackup(backup_id) => TrayAction::StartBackup(backup_id.clone()),
            Self::EjectDestination(dest_id) => TrayAction::EjectDestination(dest_id.clone()),
        }
    }
}

/// Buttons of a failed backup run: «Details» and the action that fixes the error, else «Retry».
pub(crate) fn failed_backup_actions(
    run_id: &str,
    backup_id: &str,
    fix: Option<RecoveryAction>,
) -> Vec<NotificationAction> {
    let second = match fix {
        Some(action) => NotificationAction::FixRun {
            run_id: run_id.to_string(),
            action,
        },
        None => NotificationAction::RetryBackup(backup_id.to_string()),
    };
    vec![NotificationAction::ShowRun(run_id.to_string()), second]
}

/// Buttons of a backup run with a warning: «Details» and, when the run offers one, the action
/// from the error table.
pub(crate) fn warning_actions(
    run_id: &str,
    fix: Option<RecoveryAction>,
) -> Vec<NotificationAction> {
    let mut actions = vec![NotificationAction::ShowRun(run_id.to_string())];
    if let Some(action) = fix {
        actions.push(NotificationAction::FixRun {
            run_id: run_id.to_string(),
            action,
        });
    }
    actions
}

/// Buttons of an overdue backup: «Details» (backup detail) and «Retry».
pub(crate) fn overdue_actions(backup_id: &str) -> Vec<NotificationAction> {
    vec![
        NotificationAction::ShowBackup(backup_id.to_string()),
        NotificationAction::RetryBackup(backup_id.to_string()),
    ]
}

/// Buttons of a failed maintenance run: «Details» only.
pub(crate) fn maintenance_actions(run_id: &str) -> Vec<NotificationAction> {
    vec![NotificationAction::ShowRun(run_id.to_string())]
}

/// Notifications that are still open, so a later click can be routed.
const MAX_OPEN_NOTIFICATIONS: usize = 64;

/// Sends notifications over one session connection and turns clicks on their buttons
/// (`ActionInvoked`, which a notification server may send only to the connection that sent the
/// notification) into [`TrayAction`]s for the daemon's event loop.
struct ActionRouter {
    conn: Connection,
    /// Notification id and its buttons, oldest first.
    open: Mutex<VecDeque<(u32, Vec<NotificationAction>)>>,
    actions: Mutex<Option<mpsc::Sender<TrayAction>>>,
    listening: StopSignal,
}

impl ActionRouter {
    fn remember(&self, id: u32, actions: &[NotificationAction]) {
        let mut open = self.open.lock_unpoisoned();
        open.retain(|(known, _)| *known != id);
        if open.len() >= MAX_OPEN_NOTIFICATIONS {
            open.pop_front();
        }
        open.push_back((id, actions.to_vec()));
    }

    fn closed(&self, id: u32) {
        self.open
            .lock_unpoisoned()
            .retain(|(known, _)| *known != id);
    }

    /// The button `key` of notification `id` was clicked; a resident notification stays open,
    /// so the same button can be clicked again.
    fn invoked(&self, id: u32, key: &str) {
        let action = self
            .open
            .lock_unpoisoned()
            .iter()
            .find(|(known, _)| *known == id)
            .and_then(|(_, actions)| actions.iter().find(|a| a.key() == key).cloned());
        if let Some(action) = action
            && let Some(tx) = self.actions.lock_unpoisoned().as_ref()
        {
            let _ = tx.send(action.tray_action());
        }
    }

    fn stop(&self) {
        self.listening.stop();
        self.actions.lock_unpoisoned().take();
        self.open.lock_unpoisoned().clear();
    }
}

fn router_slot() -> &'static Mutex<Option<Arc<ActionRouter>>> {
    static ROUTER: OnceLock<Mutex<Option<Arc<ActionRouter>>>> = OnceLock::new();
    ROUTER.get_or_init(|| Mutex::new(None))
}

fn current_router() -> Option<Arc<ActionRouter>> {
    router_slot().lock_unpoisoned().clone()
}

/// Routes clicks on notification buttons to `actions` from now on; without a session bus the
/// notifications have no buttons.
pub(crate) fn install_action_router(actions: mpsc::Sender<TrayAction>) {
    let subscribed = block_on(async {
        let conn = Connection::session().await?;
        let messages = notification_signals(&conn).await?;
        Ok::<_, zbus::Error>((conn, messages))
    });
    let (conn, messages) = match subscribed {
        Ok(subscribed) => subscribed,
        Err(err) => {
            eprintln!("kestic-daemon: notification buttons unavailable: {err}");
            return;
        }
    };
    let router = Arc::new(ActionRouter {
        conn,
        open: Mutex::new(VecDeque::new()),
        actions: Mutex::new(Some(actions)),
        listening: StopSignal::default(),
    });
    let listener = Arc::clone(&router);
    thread::spawn(move || block_on(listen_for_clicks(&listener, messages)));
    if let Some(old) = router_slot().lock_unpoisoned().replace(router) {
        old.stop();
    }
}

/// Stops routing clicks: the daemon's event loop is gone.
pub(crate) fn uninstall_action_router() {
    if let Some(old) = router_slot().lock_unpoisoned().take() {
        old.stop();
    }
}

async fn notification_signals(conn: &Connection) -> zbus::Result<MessageStream> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(NOTIFICATIONS_NAME)
        .path(NOTIFICATIONS_PATH)
        .build()?;
    MessageStream::for_match_rule(rule, conn, NonZeroUsize::new(MAX_OPEN_NOTIFICATIONS)).await
}

async fn listen_for_clicks(router: &ActionRouter, mut messages: MessageStream) {
    while let Some(Some(msg)) = router.listening.until_stopped(messages.next()).await {
        let Ok(msg) = msg else { continue };
        // Only the notification server may report clicks; anyone on the bus can send a signal
        // that looks like one.
        if !sent_by_notification_server(&router.conn, &msg).await {
            continue;
        }
        let header = msg.header();
        match header.member().map(zbus::names::MemberName::as_str) {
            Some("ActionInvoked") => {
                if let Ok((id, key)) = msg.body().deserialize::<(u32, String)>() {
                    router.invoked(id, &key);
                }
            }
            Some("NotificationClosed") => {
                if let Ok((id, _reason)) = msg.body().deserialize::<(u32, u32)>() {
                    router.closed(id);
                }
            }
            _ => {}
        }
    }
}

async fn sent_by_notification_server(conn: &Connection, msg: &zbus::Message) -> bool {
    let header = msg.header();
    let Some(sender) = header.sender() else {
        return false;
    };
    let Ok(proxy) = DBusProxy::new(conn).await else {
        return false;
    };
    let Ok(name) = BusName::try_from(NOTIFICATIONS_NAME) else {
        return false;
    };
    proxy
        .get_name_owner(name)
        .await
        .is_ok_and(|owner| owner.as_str() == sender.as_str())
}

async fn notification_service_available(conn: &Connection) -> bool {
    let Ok(proxy) = DBusProxy::new(conn).await else {
        return false;
    };
    let Ok(bus_name) = BusName::try_from(NOTIFICATIONS_NAME) else {
        return false;
    };
    if proxy.name_has_owner(bus_name).await.unwrap_or(false) {
        return true;
    }
    proxy
        .list_activatable_names()
        .await
        .is_ok_and(|names| names.iter().any(|n| n.as_str() == NOTIFICATIONS_NAME))
}

/// Checks whether desktop notifications for `event` are enabled in [`NotificationSettings`].
fn is_event_enabled(
    settings: &kestic_core::model::NotificationSettings,
    event: KesticEvent,
) -> bool {
    match event {
        KesticEvent::BackupFailed => settings.on_error,
        KesticEvent::BackupWarning => settings.on_warning,
        KesticEvent::BackupOverdue | KesticEvent::UnpluggedReminder => settings.on_overdue,
        KesticEvent::MaintenanceFailed => settings.on_maintenance_failed,
        KesticEvent::ResticUpdateAvailable => settings.on_restic_update,
        KesticEvent::ManualRunBlocked
        | KesticEvent::RestoreFinished
        | KesticEvent::RestoreFailed
        | KesticEvent::RemovableBackupFinished
        | KesticEvent::CloseHint => true,
    }
}

/// Sends a notification with the buttons `actions` only when enabled in
/// [`NotificationSettings`].
pub(crate) fn send_configured_notification(
    settings: &kestic_core::model::NotificationSettings,
    event: KesticEvent,
    summary: &str,
    body: &str,
    actions: &[NotificationAction],
) -> zbus::Result<u32> {
    if !is_event_enabled(settings, event) {
        return Ok(0);
    }
    send_notification(event, summary, body, actions)
}

/// Sends a notification without buttons; see [`send_notification`].
pub(crate) fn send_event_notification(
    event: KesticEvent,
    summary: &str,
    body: &str,
) -> zbus::Result<u32> {
    send_notification(event, summary, body, &[])
}

/// Sends a notification via `org.freedesktop.Notifications` with `desktop-entry`,
/// `x-kde-eventId`, `Urgency::Normal`, the event's [`Lifetime`] and the buttons `actions`; returns
/// its id, 0 without a notification server.
fn send_notification(
    event: KesticEvent,
    summary: &str,
    body: &str,
    actions: &[NotificationAction],
) -> zbus::Result<u32> {
    // Without the router nobody would hear the clicks, so the notification has no buttons.
    let router = current_router();
    let actions = if router.is_some() { actions } else { &[] };
    let n = event_notification(event, summary, body, actions);
    let mut hints: HashMap<&str, Variant<'_>> = n.hints.iter().map(Into::into).collect();
    // notify-rust does not pass the custom hint on under its own name.
    hints.insert("x-kde-eventId", Variant::from(event.as_str()));
    let reply = block_on(async {
        let conn = match &router {
            Some(router) => router.conn.clone(),
            None => Connection::session().await?,
        };
        if !notification_service_available(&conn).await {
            return Ok(None);
        }
        conn.call_method(
            Some(NOTIFICATIONS_NAME),
            NOTIFICATIONS_PATH,
            Some(NOTIFICATIONS_NAME),
            "Notify",
            &(
                &n.appname,
                0u32,
                &n.icon,
                &n.summary,
                &n.body,
                &n.actions,
                hints,
                i32::from(n.timeout),
            ),
        )
        .await
        .map(Some)
    })?;
    let Some(reply) = reply else {
        return Ok(0);
    };
    let id: u32 = reply.body().deserialize()?;
    if let Some(router) = router
        && !actions.is_empty()
    {
        router.remember(id, actions);
    }
    Ok(id)
}

fn event_notification(
    event: KesticEvent,
    summary: &str,
    body: &str,
    actions: &[NotificationAction],
) -> Notification {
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
    for action in actions {
        notification.action(action.key(), &action.label());
    }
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
            let n = event_notification(event, "s", "b", &[]);
            assert!(
                n.hints.contains(&Hint::Urgency(Urgency::Normal)),
                "(a) {event:?}: urgency Normal"
            );
            assert!(is_resident(&n), "(b) {event:?}: resident");
            assert_eq!(n.timeout, Timeout::Never, "(b) {event:?}: no expiry");
        }
        let finished = event_notification(KesticEvent::RestoreFinished, "s", "b", &[]);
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
            (KesticEvent::UnpluggedReminder, Lifetime::Transient),
            (KesticEvent::ResticUpdateAvailable, Lifetime::Transient),
            (KesticEvent::ManualRunBlocked, Lifetime::Transient),
            (KesticEvent::RestoreFinished, Lifetime::Transient),
            (KesticEvent::RemovableBackupFinished, Lifetime::Transient),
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

    /// AC-M6-25-3 (a) at most two buttons on every notification; (c) the second one is the action
    /// from the error table when the run offers one, else «Retry» (failed backup, overdue);
    /// failed maintenance offers «Details» only, a warning «Details» plus its action.
    #[test]
    fn ac_m6_25_3_a_c_buttons_per_event() {
        let fix = RecoveryAction::UpdateStoredPassword;
        let cases = [
            (
                "failed backup with an action",
                failed_backup_actions("r1", "b1", Some(fix)),
                vec![
                    NotificationAction::ShowRun("r1".into()),
                    NotificationAction::FixRun {
                        run_id: "r1".into(),
                        action: fix,
                    },
                ],
            ),
            (
                "failed backup without an action",
                failed_backup_actions("r1", "b1", None),
                vec![
                    NotificationAction::ShowRun("r1".into()),
                    NotificationAction::RetryBackup("b1".into()),
                ],
            ),
            (
                "overdue backup",
                overdue_actions("b1"),
                vec![
                    NotificationAction::ShowBackup("b1".into()),
                    NotificationAction::RetryBackup("b1".into()),
                ],
            ),
            (
                "failed maintenance",
                maintenance_actions("r2"),
                vec![NotificationAction::ShowRun("r2".into())],
            ),
            (
                "warning with an action",
                warning_actions("r3", Some(RecoveryAction::AddToExcludes)),
                vec![
                    NotificationAction::ShowRun("r3".into()),
                    NotificationAction::FixRun {
                        run_id: "r3".into(),
                        action: RecoveryAction::AddToExcludes,
                    },
                ],
            ),
            (
                "warning without an action",
                warning_actions("r3", None),
                vec![NotificationAction::ShowRun("r3".into())],
            ),
        ];
        for (what, actions, expected) in cases {
            assert!(actions.len() <= 2, "(a) {what}: at most two: {actions:?}");
            assert_eq!(actions, expected, "(c) {what}");
        }
    }

    /// AC-M6-25-3 (b) «Details» opens the run detail (error) or the backup detail (overdue);
    /// (c) «Retry» starts the backup, the action from the error table opens the run detail that
    /// carries it out.
    #[test]
    fn ac_m6_25_3_b_c_buttons_lead_to_daemon_actions() {
        assert_eq!(
            NotificationAction::ShowRun("r1".into()).tray_action(),
            TrayAction::OpenRun {
                run_id: "r1".into(),
                fix: false
            },
            "(b) run detail"
        );
        assert_eq!(
            NotificationAction::ShowBackup("b1".into()).tray_action(),
            TrayAction::OpenBackup("b1".into()),
            "(b) backup detail"
        );
        assert_eq!(
            NotificationAction::RetryBackup("b1".into()).tray_action(),
            TrayAction::StartBackup("b1".into()),
            "(c) retry starts the backup"
        );
        assert_eq!(
            NotificationAction::FixRun {
                run_id: "r1".into(),
                action: RecoveryAction::UpdateStoredPassword
            }
            .tray_action(),
            TrayAction::OpenRun {
                run_id: "r1".into(),
                fix: true
            },
            "(c) the action from the error table"
        );
    }

    /// AC-M6-25-3: the buttons go on the wire as key and label pairs.
    #[test]
    fn ac_m6_25_3_buttons_are_sent_as_key_and_label() {
        let n = event_notification(
            KesticEvent::BackupFailed,
            "s",
            "b",
            &failed_backup_actions("r1", "b1", None),
        );
        assert_eq!(
            n.actions,
            vec!["details", "Details", "retry", "Retry"],
            "keys and labels alternate"
        );
    }
}

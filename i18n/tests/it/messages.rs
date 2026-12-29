// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the code → msgid mapping (`kestic_i18n::messages`).

use kestic_i18n::codes::{
    BlockedReason, BlockingKind, ConnectionNoteCode, ConnectionTestCode, ErrorKind,
    OverallStatusKind, PendingReasonCode, RecoveryAction, ResticStatusCode, RunKindCode,
    RunProgressPhase, ServiceErrorCode, SkipReason, SourceStatus,
};
use kestic_i18n::messages::{
    ActiveRunInfo, Message, OverallCounts, ResticStatusParams, UiText, active_run_message,
    connection_test_text, overall_headline, overall_subtitle, rounded_percent,
};

/// AC-M6-45-4 (a): the text names both short IDs, the found one first.
#[test]
fn ac_m6_45_4_a_other_repository_names_both_short_ids() {
    let text = kestic_i18n::messages::other_repository_message("1a2b3c4d 5e6f7a8b");
    assert_eq!(
        text.english(),
        "There is a different repository at this address (ID 1a2b3c4d, expected 5e6f7a8b)."
    );
}

/// AC-M6-45-4 (b): without a known ID the text stays free of the ID clause.
#[test]
fn ac_m6_45_4_b_other_repository_without_ids_has_no_id_clause() {
    let text = kestic_i18n::messages::other_repository_message("");
    assert_eq!(
        text.english(),
        "There is a different repository at this address."
    );
}

/// `unknown` depends on exit code and warning; all other kinds ignore both
/// (see `every_error_kind_maps_to_its_msgid`).
#[test]
fn unknown_error_kind_message_depends_on_exit_code_and_warning() {
    assert_eq!(
        ErrorKind::Unknown.message(Some(42), false),
        Message::with_args("Unknown error (code %1)", &["42"])
    );
    assert_eq!(
        ErrorKind::Unknown.message(Some(1), false).english(),
        "Backup command failed"
    );
    assert_eq!(
        ErrorKind::Unknown.message(None, true).english(),
        "Backed up with warning"
    );
}

#[test]
fn pending_reason_codes_map_to_waiting_lines() {
    assert_eq!(
        PendingReasonCode::Backoff
            .waiting_message("12:00")
            .english(),
        "Waiting: next attempt at 12:00"
    );
    assert_eq!(
        PendingReasonCode::Backoff.waiting_message("").english(),
        "Waiting: next attempt at –"
    );
    assert_eq!(
        PendingReasonCode::OnBattery
            .condition_message(Some(40), &[])
            .english(),
        "AC power (battery 40%)"
    );
    assert_eq!(
        PendingReasonCode::WrongNetwork
            .condition_message(None, &["Home".to_string(), "Office".to_string()])
            .english(),
        "allowed network (Home, Office)"
    );
}

#[test]
fn source_blocked_and_skip_codes_map_to_texts() {
    assert_eq!(
        BlockedReason::waiting_message(None, None).english(),
        "Waiting: unavailable"
    );
    assert_eq!(
        BlockedReason::SourceUnavailable
            .manual_block_message("Docs")
            .english(),
        "Cannot back up ‘Docs’: source is unavailable."
    );
    assert_eq!(
        SkipReason::Error.text(Some(ErrorKind::SecretStoreLocked), Some("raw")),
        UiText::Message(Message::new(
            "The password store (KWallet) is locked. Kestic cannot access the destinations."
        ))
    );
    assert_eq!(
        SkipReason::Error.text(Some(ErrorKind::Unknown), Some("raw detail")),
        UiText::Raw("raw detail".to_string())
    );
    assert_eq!(
        SkipReason::PermanentError.text(Some(ErrorKind::WrongPassword), None),
        UiText::Message(Message::new("Permanent error, needs fixing"))
    );
}

#[test]
fn restic_blocking_and_connection_texts() {
    assert_eq!(
        ResticStatusCode::TooOld
            .message(&ResticStatusParams {
                found_version: Some("0.17.3"),
                min_version: "0.18.0",
                ..ResticStatusParams::default()
            })
            .english(),
        "restic 0.17.3 is too old; Kestic needs at least 0.18.0"
    );
    assert_eq!(
        connection_test_text(false, Some(ConnectionTestCode::DuplicateLocation), "NAS"),
        UiText::Message(Message::with_args(
            "This location is already used by destination ‘%1’.",
            &["NAS"]
        ))
    );
    assert_eq!(
        connection_test_text(false, Some(ConnectionTestCode::WrongPassword), "raw"),
        UiText::Message(Message::new("Saved password does not match"))
    );
    assert_eq!(
        connection_test_text(false, Some(ConnectionTestCode::CommandFailed), "raw"),
        UiText::Raw("raw".to_string())
    );
    assert_eq!(
        connection_test_text(true, None, ""),
        UiText::Message(Message::new("Reachable"))
    );
}

fn counts(kind: OverallStatusKind) -> OverallCounts {
    OverallCounts {
        kind,
        failed: 0,
        overdue: 0,
        destination_problems: 0,
        warning: 0,
        waiting: 0,
        backups: 3,
        paused: false,
    }
}

#[test]
fn overall_headline_follows_the_priority_order() {
    let run = ActiveRunInfo {
        name: "Z",
        kind: RunKindCode::Backup,
        phase: RunProgressPhase::ScanFinished,
        percent_done: 45.6,
        errors: 0,
    };
    let maint = ActiveRunInfo {
        name: "NAS",
        kind: RunKindCode::Maintenance,
        phase: RunProgressPhase::Scanning,
        percent_done: 0.0,
        errors: 0,
    };
    let mut c = counts(OverallStatusKind::Error);
    c.failed = 2;
    c.overdue = 1;
    assert_eq!(
        overall_headline(&c, Some(&run), None).english(),
        "2 backups failed"
    );
    assert_eq!(
        overall_subtitle(&c, Some(&run)).map(|m| m.english()),
        Some("Currently running: Z (46%)".to_string())
    );
    assert_eq!(
        overall_subtitle(&c, Some(&maint)).map(|m| m.english()),
        Some("Maintaining NAS".to_string())
    );
    assert_eq!(
        overall_headline(&c, None, Some(Message::new("blocked"))).english(),
        "blocked"
    );
    let running = counts(OverallStatusKind::Running);
    assert_eq!(
        overall_headline(&running, Some(&run), None).english(),
        "Z: backing up · 46%"
    );
    assert_eq!(overall_subtitle(&running, Some(&run)), None);
    let mut waiting = counts(OverallStatusKind::Pending);
    waiting.waiting = 2;
    assert_eq!(
        overall_headline(&waiting, None, None).english(),
        "2 of 3 backups waiting"
    );
    waiting.paused = true;
    assert_eq!(
        overall_headline(&waiting, None, None).english(),
        "Schedules paused · 2 backups waiting"
    );
    assert_eq!(
        overall_headline(&counts(OverallStatusKind::Paused), None, None).english(),
        "Schedules paused"
    );
    let mut empty = counts(OverallStatusKind::NeverRun);
    empty.backups = 0;
    assert_eq!(
        overall_headline(&empty, None, None).english(),
        "No backups configured yet"
    );
    assert_eq!(
        overall_headline(&counts(OverallStatusKind::Interrupted), None, None).english(),
        "Last run interrupted"
    );
    assert_eq!(
        overall_headline(&counts(OverallStatusKind::Ok), None, None).english(),
        "All data backed up"
    );
}

/// AC-M19-875-1, AC-M19-875-2, AC-M19-875-3 (a): destination problems sit after failed/overdue
/// backups and before backup warnings, active runs, waiting, paused, and ok.
#[test]
fn ac_m19_875_headline_destination_problems_and_priority() {
    let mut one_dest = counts(OverallStatusKind::Ok);
    one_dest.destination_problems = 1;
    assert_eq!(
        overall_headline(&one_dest, None, None).english(),
        "1 destination has a problem",
        "AC-M19-875-1(a): singular destination problem"
    );

    let mut two_dests = counts(OverallStatusKind::Warning);
    two_dests.destination_problems = 2;
    two_dests.warning = 1;
    assert_eq!(
        overall_headline(&two_dests, None, None).english(),
        "2 destinations have a problem",
        "AC-M19-875-1(a): plural destination problems override backup warning"
    );

    let mut failed_and_dest = counts(OverallStatusKind::Error);
    failed_and_dest.failed = 1;
    failed_and_dest.destination_problems = 1;
    assert_eq!(
        overall_headline(&failed_and_dest, None, None).english(),
        "1 backup failed",
        "AC-M19-875-2: failed backup takes precedence over destination problem"
    );

    let mut overdue_and_dest = counts(OverallStatusKind::Overdue);
    overdue_and_dest.overdue = 1;
    overdue_and_dest.destination_problems = 1;
    assert_eq!(
        overall_headline(&overdue_and_dest, None, None).english(),
        "1 backup overdue",
        "overdue backup takes precedence over destination problem"
    );

    let ok = counts(OverallStatusKind::Ok);
    assert_eq!(
        overall_headline(&ok, None, None).english(),
        "All data backed up",
        "AC-M19-875-3(a): no problem leaves headline unchanged"
    );
}

#[test]
fn placeholders_are_substituted_once() {
    let m = Message::with_args("%1 · %2 (%1%) %3", &["a%2", "b"]);
    assert_eq!(m.english(), "a%2 · b (a%2%) %3");
}

/// Checks that `table` lists every variant of `all` exactly once and that each variant maps to
/// its msgid (`None` = shown as raw detail).
fn assert_table<T>(all: &[T], table: &[(T, Option<&str>)], text: impl Fn(T) -> UiText)
where
    T: Copy + std::fmt::Debug + PartialEq,
{
    assert_eq!(table.len(), all.len(), "table must list every variant once");
    for variant in all {
        let (_, expected) = table
            .iter()
            .find(|(v, _)| v == variant)
            .unwrap_or_else(|| panic!("{variant:?} missing in table"));
        let actual = match text(*variant) {
            UiText::Message(m) => Some(m.msgid),
            UiText::Raw(_) => None,
        };
        assert_eq!(actual, *expected, "{variant:?}");
    }
}

fn msg(m: Message) -> UiText {
    UiText::Message(m)
}

#[test]
fn every_error_kind_maps_to_its_msgid() {
    use ErrorKind as E;
    let table = [
        (E::WrongPassword, Some("Saved password does not match")),
        (E::RepoMissing, Some("Repository is missing")),
        (E::Locked, Some("Repository is locked")),
        (E::DestinationUnreachable, Some("Destination unreachable")),
        (E::SourceUnavailable, Some("Source unavailable")),
        (E::AuthFailed, Some("Login to the destination failed")),
        (
            E::IncompleteSnapshot,
            Some("Backed up – except some files that Kestic could not read."),
        ),
        (
            E::RetentionPending,
            Some("Backed up, retention not applied yet"),
        ),
        (
            E::AppendOnly,
            Some(
                "The destination only allows appending. Retention cannot remove old snapshots here.",
            ),
        ),
        (E::Cancelled, Some("Cancelled by user")),
        (
            E::SecretStoreLocked,
            Some("The password store (KWallet) is locked. Kestic cannot access the destinations."),
        ),
        (
            E::ResticUnavailable,
            Some("restic is unavailable or too old."),
        ),
        (E::HostKeyUnknown, Some("Unknown server")),
        (
            E::HostKeyChanged,
            Some("The server identifies itself differently than before"),
        ),
        (
            E::CertificateUntrusted,
            Some(
                "The server’s certificate is not trusted. Install the server’s certificate authority in the system.",
            ),
        ),
        (
            E::PathNotInSnapshot,
            Some("The chosen folder does not exist in the snapshot"),
        ),
        (
            E::SnapshotMissing,
            Some("The snapshot no longer exists at the destination"),
        ),
        (
            E::InvalidTarget,
            Some("This folder cannot be used for the restore"),
        ),
        (E::Unknown, Some("Backup command failed")),
    ];
    assert_table(&ErrorKind::ALL, &table, |k| msg(k.message(None, false)));
    // `text`: `unknown` with a detail shows the detail raw, `invalid_target` names the folder.
    let raw_unknown = table.map(|(k, m)| match k {
        E::Unknown => (k, None),
        E::InvalidTarget => (
            k,
            Some("Cannot safely restore to %1. Choose ‘Into a new folder’ instead."),
        ),
        _ => (k, m),
    });
    assert_table(&ErrorKind::ALL, &raw_unknown, |k| k.text(Some("raw")));
}

#[test]
fn every_pending_reason_maps_to_its_msgids() {
    use PendingReasonCode as P;
    let waiting = [
        (P::SourceUnavailable, Some("Waiting: source unavailable")),
        (
            P::DestinationUnreachable,
            Some("Waiting: destination unreachable"),
        ),
        (P::OnBattery, Some("Waiting: AC power")),
        (P::NoNetwork, Some("Waiting: network")),
        (P::Metered, Some("Waiting: unmetered connection")),
        (P::WrongNetwork, Some("Waiting: allowed network")),
        (P::Queue, Some("Waiting: another run on this destination")),
        (P::Backoff, Some("Waiting: next attempt at %1")),
    ];
    assert_table(&P::ALL, &waiting, |c| msg(c.waiting_message("")));
    let condition = [
        (P::SourceUnavailable, Some("source available")),
        (P::DestinationUnreachable, Some("destination reachable")),
        (P::OnBattery, Some("AC power")),
        (P::NoNetwork, Some("network connection")),
        (P::Metered, Some("unmetered connection")),
        (P::WrongNetwork, Some("allowed network (%1)")),
        (P::Queue, Some("another run on this destination")),
        (P::Backoff, Some("waiting time before next attempt")),
    ];
    assert_table(&P::ALL, &condition, |c| msg(c.condition_message(None, &[])));
}

#[test]
fn every_source_blocked_and_skip_code_maps_to_its_msgid() {
    use SourceStatus as S;
    let source = [
        (S::PathMissing, Some("Source unavailable")),
        (
            S::DriveNotMounted,
            Some("Source unavailable: drive not mounted"),
        ),
        (
            S::DriveMismatch,
            Some("Source unavailable: different drive"),
        ),
        (S::DriveEmpty, Some("Source unavailable: folder is empty")),
    ];
    assert_table(&S::ALL, &source, |s| msg(SourceStatus::message(Some(s))));

    use BlockedReason as B;
    let reason = [
        (B::SourceUnavailable, Some("Source unavailable")),
        (B::DestinationUnreachable, Some("Destination unreachable")),
        (B::ConditionNotMet, Some("Run conditions not met")),
    ];
    assert_table(&B::ALL, &reason, |r| msg(r.message(None)));
    let manual = [
        (
            B::SourceUnavailable,
            Some("Cannot back up ‘%1’: source is unavailable."),
        ),
        (
            B::DestinationUnreachable,
            Some("Cannot back up ‘%1’: destination is unreachable."),
        ),
        (
            B::ConditionNotMet,
            Some("Cannot back up ‘%1’: run conditions are not met."),
        ),
    ];
    assert_table(&B::ALL, &manual, |r| msg(r.manual_block_message("B")));

    use SkipReason as K;
    let skip = [
        (K::PermanentError, Some("Permanent error, needs fixing")),
        (K::SourceUnavailable, Some("Source unavailable")),
        (K::DestinationUnreachable, Some("Destination unreachable")),
        (K::ConditionNotMet, Some("Run conditions not met")),
        (K::Error, Some("Backup command failed")),
    ];
    assert_table(&K::ALL, &skip, |r| r.text(None, None));
}

#[test]
fn every_restic_blocking_and_action_code_maps_to_its_msgid() {
    use ResticStatusCode as R;
    let restic = [
        (R::NotFound, Some("restic not found; at least %1 required")),
        (
            R::TooOld,
            Some("restic %1 is too old; Kestic needs at least %2"),
        ),
        (
            R::InvalidCustomPath,
            Some("Custom restic path is invalid (%1): %2"),
        ),
        (
            R::UnreadableVersion,
            Some("Cannot read the restic version (%1)"),
        ),
    ];
    assert_table(&R::ALL, &restic, |c| {
        msg(c.message(&ResticStatusParams::default()))
    });

    let blocking = [
        (
            BlockingKind::SecretStoreLocked,
            Some("The password store (KWallet) is locked. Kestic cannot access the destinations."),
        ),
        (
            BlockingKind::ResticUnavailable,
            Some("restic is unavailable or too old."),
        ),
    ];
    assert_table(&BlockingKind::ALL, &blocking, |k| msg(k.message(None)));

    use RecoveryAction as A;
    let actions = [
        (A::UpdateStoredPassword, Some("Update Saved Password…")),
        (A::AddToExcludes, Some("Add to Exclude Rules…")),
        (A::CheckResticSource, Some("Configure restic Source…")),
        (A::UnlockRepository, Some("Release Lock…")),
    ];
    assert_table(&A::ALL, &actions, |a| msg(a.label_message()));
}

#[test]
fn every_connection_test_code_maps_to_its_msgid() {
    use ConnectionTestCode as C;
    let connection = [
        (C::InvalidInput, None),
        (
            C::DuplicateLocation,
            Some("This location is already used by destination ‘%1’."),
        ),
        (C::DestinationUnreachable, Some("Destination unreachable")),
        (
            C::RepositoryExists,
            Some(
                "This folder already contains a restic repository. Choose ‘Connect existing repository’ instead.",
            ),
        ),
        (
            C::NotWritable,
            Some("Kestic cannot write to the folder: %1"),
        ),
        (
            C::MissingPassword,
            Some("No backup password entered or saved."),
        ),
        (
            C::SecretStoreLocked,
            Some("The password store (KWallet) is locked. Kestic cannot access the destinations."),
        ),
        (C::Internal, None),
        (
            C::ResticUnavailable,
            Some("restic is unavailable or too old."),
        ),
        (C::WrongPassword, Some("Saved password does not match")),
        (
            C::AuthFailed,
            Some("The destination rejected the login. Check the access data and test again."),
        ),
        (C::RepositoryMissing, Some("No backup here.")),
        (C::CommandFailed, None),
        (C::DaemonUnreachable, None),
        (
            C::NotALocalPath,
            Some(
                "‘%1’ is a network address, not a folder on this computer. restic cannot use it; choose a local or mounted folder.",
            ),
        ),
        (
            C::NotResponding,
            Some("The server does not respond. Check the address and test again."),
        ),
        (
            C::UnsupportedScheme,
            Some("The repository URL must start with b2:, azure:, gs:, swift: or rclone:."),
        ),
        (
            C::ReservedVariable,
            Some(
                "Kestic does not pass the variable ‘%1’ to restic. Use only capital letters, digits and underscores. Names starting with RESTIC_PASSWORD, RESTIC_REPOSITORY, LD_ or XDG_ are not allowed. Neither are RESTIC_KEY_HINT, PATH, HOME, TMPDIR, GCONV_PATH and the address of the session bus.",
            ),
        ),
        (
            C::ProgramMissing,
            Some(
                "This destination needs the program ‘%1’, which is not installed. Install it with ‘sudo apt install %1’ and test again.",
            ),
        ),
        (
            C::UnknownHostKey,
            Some("Unknown server. Compare its fingerprint and trust it to continue."),
        ),
        (
            C::HostKeyChanged,
            Some(
                "The server identifies itself differently than before. This can be an attack. Ask the operator of the server. Old entry: %1",
            ),
        ),
        (
            C::CertificateUntrusted,
            Some(
                "The server’s certificate is not trusted. Install the server’s certificate authority in the system.",
            ),
        ),
        (
            C::SshKeyRejected,
            Some(
                "The server rejected the login with your SSH key. Copy your public key to the server with ssh-copy-id, or load the key into the ssh-agent. Then test again.",
            ),
        ),
        (
            C::JumpHostUnsupported,
            Some("Servers behind a jump host are not supported yet."),
        ),
        (
            C::OtherRepository,
            Some("There is a different repository at this address."),
        ),
        (
            C::CredentialsRequired,
            Some(
                "Enter the access data again. Kestic uses saved access data only for the server they were entered for.",
            ),
        ),
        (
            C::SecretInUrl,
            Some(
                "The repository URL contains the secret parameter ‘%1’. Enter it as a secret variable instead.",
            ),
        ),
        (
            C::CredentialsNotEntered,
            Some(
                "Enter one of these variables in this destination: %1. Kestic uses no other access data.",
            ),
        ),
        (
            C::UnusableSshName,
            Some(
                "The ssh configuration gives this server the name ‘%1’, which Kestic cannot enter in known_hosts. Check HostName and HostKeyAlias in the ssh configuration.",
            ),
        ),
        (
            C::UnquotablePath,
            Some(
                "Kestic cannot pass the path ‘%1’ to ssh: it contains a quote, backslash, percent sign, dollar sign or control character. SFTP destinations do not work while HOME or XDG_DATA_HOME points to such a folder.",
            ),
        ),
        (
            C::SshConfigTimeout,
            Some(
                "ssh did not finish reading its configuration in time. Check the commands the ssh configuration runs (Match exec) and test again.",
            ),
        ),
        (
            C::SftpUnavailable,
            Some(
                "The server accepts the login but does not offer SFTP. Turn on SFTP on the server (in sshd_config: Subsystem sftp) and test again.",
            ),
        ),
    ];
    assert_table(&C::ALL, &connection, |c| c.text("x"));
}

#[test]
fn every_connection_note_code_maps_to_its_msgid() {
    let notes = [
        (
            ConnectionNoteCode::CifsShare,
            Some(
                "This folder is on a CIFS/SMB network share. restic advises against repositories on such shares. Use ‘NAS / Server via SSH’ instead.",
            ),
        ),
        (
            ConnectionNoteCode::BucketMissing,
            Some(
                "Bucket ‘%1’ does not exist yet. Kestic creates it when the destination is added.",
            ),
        ),
    ];
    assert_table(&ConnectionNoteCode::ALL, &notes, |n| {
        UiText::Message(n.message("x"))
    });
}

#[test]
fn every_service_error_code_maps_to_its_msgid() {
    use ServiceErrorCode as S;
    let table = [
        (S::InvalidInput, Some("Invalid input.")),
        (S::NotFound, Some("The item no longer exists.")),
        (
            S::InUse,
            Some("Remove or reassign all backups on this destination first."),
        ),
        (
            S::ManualRunBlocked,
            Some("Backup could not start because source or destination is unavailable."),
        ),
        (S::DestinationUnreachable, Some("Destination unreachable")),
        (
            S::WrongPassword,
            Some("Wrong password: the repository rejected this password."),
        ),
        (S::AuthFailed, Some("Login to the destination failed")),
        (
            S::SecretStoreLocked,
            Some("The password store (KWallet) is locked. Kestic cannot access the destinations."),
        ),
        (
            S::ResticUnavailable,
            Some("restic is unavailable or too old."),
        ),
        (
            S::AlreadyRunning,
            Some("Another run is already active on this destination."),
        ),
        (
            S::LockInUse,
            Some("Cannot release the lock: another program still uses the repository."),
        ),
        (
            S::DuplicateLocation,
            Some("This location is already used by another destination."),
        ),
        (
            S::HostKeyUnknown,
            Some("Unknown server: test the connection and trust the server first."),
        ),
        (
            S::HostKeyChanged,
            Some("The server identifies itself differently than before"),
        ),
        (
            S::PreviewRequired,
            Some("Check the preview again before restoring; it is missing or outdated."),
        ),
        (
            S::RestoreRunning,
            Some("A restore from this destination is running or waiting."),
        ),
        (
            S::Conflict,
            Some("Changed elsewhere in the meantime; nothing was saved."),
        ),
        (S::NotWritable, Some("The folder is not writable.")),
        (
            S::KeyFlowFailed,
            Some("The keys of this destination could not be changed as planned."),
        ),
        (
            S::InvalidPassword,
            Some(
                "The password must not start or end with a space or contain control characters (line break, tab).",
            ),
        ),
        (
            S::ReadOnlyDestination,
            Some("This destination is read-only."),
        ),
        (
            S::FuseUnavailable,
            Some(
                "Mounting as a folder is not available. FUSE (fusermount or /dev/fuse) is missing or cannot be used.",
            ),
        ),
        (S::MountBusy, Some("The mounted folder is still in use.")),
        (S::DriveBusy, Some("The drive is still in use.")),
        (
            S::Internal,
            Some("Internal error in the background service."),
        ),
        (
            S::DaemonUnreachable,
            Some("Background service unavailable."),
        ),
    ];
    assert_table(&S::ALL, &table, |c| msg(c.message()));
}

/// While restic still finds files, headline, tray, progress view and subtitle name no
/// percentage (`docs/spec/ui/hauptbereiche.md`, restic-integration «Fortschritt beim Sichern»).
#[test]
fn active_run_while_scanning_shows_no_percentage() {
    let scanning = ActiveRunInfo {
        name: "Z",
        kind: RunKindCode::Backup,
        phase: RunProgressPhase::Scanning,
        percent_done: 99.0,
        errors: 0,
    };
    let finished = ActiveRunInfo {
        phase: RunProgressPhase::ScanFinished,
        ..scanning
    };
    let mut c = counts(OverallStatusKind::Error);
    c.failed = 1;
    // (a) headline / tray / progress view text while scanning
    assert_eq!(
        active_run_message(&scanning).english(),
        "Z: backing up · looking through files"
    );
    // (b) subtitle next to failed backups while scanning
    assert_eq!(
        overall_subtitle(&c, Some(&scanning)).map(|m| m.english()),
        Some("Currently running: Z".to_string())
    );
    // (c) after the scan the percentage is back
    assert_eq!(
        active_run_message(&finished).english(),
        "Z: backing up · 99%"
    );
}

#[test]
fn rounded_percent_stays_between_zero_and_hundred() {
    assert_eq!(rounded_percent(42.5), 43);
    assert_eq!(rounded_percent(99.4), 99);
    assert_eq!(rounded_percent(99.5), 100);
    assert_eq!(rounded_percent(-3.0), 0);
    assert_eq!(rounded_percent(250.0), 100);
    assert_eq!(rounded_percent(f64::NAN), 0);
}

/// AC-M6-42-1 (e): every warning, a missing snapshot as well as a run with a warning, gives a
/// headline that names no run; (a) one backup, (b) several, (c) an error still comes first.
#[test]
fn ac_m6_42_1_e_warning_headline_says_needs_attention() {
    let mut one = counts(OverallStatusKind::Warning);
    one.warning = 1;
    assert_eq!(
        overall_headline(&one, None, None).english(),
        "1 backup needs attention",
        "(a) one backup"
    );
    let mut several = counts(OverallStatusKind::Warning);
    several.warning = 3;
    assert_eq!(
        overall_headline(&several, None, None).english(),
        "3 backups need attention",
        "(b) several backups"
    );
    let mut with_error = counts(OverallStatusKind::Error);
    with_error.warning = 2;
    with_error.failed = 1;
    assert_eq!(
        overall_headline(&with_error, None, None).english(),
        "1 backup failed",
        "(c) an error comes before the warnings"
    );
}

/// AC-M6-03-5 (FR-35, F8): saving a recovery kit inside a backed-up folder shows a post-save
/// warning instructing the user to move it and delete the copy.
#[test]
fn ac_m6_03_5_kit_file_in_source_warning_text() {
    assert_eq!(
        kestic_i18n::messages::KIT_FILE_IN_SOURCE,
        "Recovery kit saved inside a backed-up folder. Move it to a password manager or separate medium and delete this copy afterwards."
    );
}

/// Issue #482: `InterruptionReason` maps each interruption cause to its shared msgid.
#[test]
fn issue_482_interruption_reason_maps_to_shared_messages() {
    use kestic_i18n::codes::InterruptionReason;
    assert_eq!(
        InterruptionReason::Sleep.message().english(),
        "Interrupted by system sleep"
    );
    assert_eq!(
        InterruptionReason::Stop.message().english(),
        "Interrupted because Kestic was stopped"
    );
}

/// AC-M6-11-3 (a): runs (`error_kind`), connection tests, failed D-Bus calls (kit steps, starts)
/// and the status bar share one spec wording for a locked password store in English and German.
#[test]
fn ac_m6_11_3_a_locked_password_store_text_everywhere() {
    use kestic_test_support::po::{catalog, translations};
    use kestic_test_support::workspace::workspace_root;

    const EN: &str =
        "The password store (KWallet) is locked. Kestic cannot access the destinations.";
    const DE: &str =
        "Der Passwortspeicher (KWallet) ist gesperrt. Kestic kann nicht auf die Ziele zugreifen.";
    let de = translations(&catalog(&workspace_root()));

    let run = ErrorKind::SecretStoreLocked.message(None, false);
    let UiText::Message(test) = ConnectionTestCode::SecretStoreLocked.text("raw detail") else {
        panic!("(a) connection test shows the raw detail instead of the text");
    };
    let call = ServiceErrorCode::SecretStoreLocked.message();
    let bar = BlockingKind::SecretStoreLocked.message(None);

    for (label, msg) in [
        ("run", run),
        ("connection test", test),
        ("failed call", call),
        ("status bar", bar),
    ] {
        assert_eq!(msg.english(), EN, "(a) {label} text, English");
        assert_eq!(
            de.get(msg.msgid).map(String::as_str),
            Some(DE),
            "(a) {label} text, German"
        );
    }
}

/// AC-M6-20-1 (b), AC-M6-20-2 (b), AC-M6-20-3 (a)/(b): dedicated wording and German catalog
/// translations for `NotWritable`, SSH config/name/path connection-test codes, and
/// `SftpUnavailable` (distinct from `Internal` / `DestinationUnreachable` and never leaking raw
/// restic output).
#[test]
fn ac_m6_20_codes_distinct_wording_de_and_en() {
    use kestic_test_support::po::{catalog, translations};
    use kestic_test_support::workspace::workspace_root;

    let de = translations(&catalog(&workspace_root()));

    let not_writable = ServiceErrorCode::NotWritable.message();
    assert_eq!(
        not_writable.english(),
        "The folder is not writable.",
        "AC-M6-20-1 (b) English"
    );
    assert_eq!(
        de.get(not_writable.msgid).map(String::as_str),
        Some("Der Ordner ist nicht beschreibbar."),
        "AC-M6-20-1 (b) German"
    );
    assert_ne!(
        not_writable.msgid,
        ServiceErrorCode::Internal.message().msgid,
        "AC-M6-20-1 (b) distinct from Internal"
    );
    let gui_delete = "Kestic cannot delete the restic it manages: its folder is not writable.";
    assert_eq!(
        de.get(gui_delete).map(String::as_str),
        Some(
            "Kestic kann das von ihm verwaltete restic nicht löschen: Der Ordner ist nicht beschreibbar."
        ),
        "AC-M6-20-1 (b) German text in the GUI"
    );

    let UiText::Message(name) =
        connection_test_text(false, Some(ConnectionTestCode::UnusableSshName), "nas*.lan")
    else {
        panic!("AC-M6-20-2 (b) UnusableSshName must produce a message");
    };
    assert!(
        name.english().contains("‘nas*.lan’"),
        "AC-M6-20-2 (b) unusable name substitutes host: {}",
        name.english()
    );
    assert!(
        de.get(name.msgid).is_some_and(|t| t.contains("„%1“")),
        "AC-M6-20-2 (b) German unusable name placeholder"
    );

    let UiText::Message(path) = connection_test_text(
        false,
        Some(ConnectionTestCode::UnquotablePath),
        "/home/o'brien",
    ) else {
        panic!("AC-M6-20-2 (b) UnquotablePath must produce a message");
    };
    assert!(
        path.english().contains("‘/home/o'brien’"),
        "AC-M6-20-2 (b) unquotable path substitutes path: {}",
        path.english()
    );
    assert!(
        de.get(path.msgid).is_some_and(|t| t.contains("„%1“")),
        "AC-M6-20-2 (b) German unquotable path placeholder"
    );

    let UiText::Message(timeout) =
        connection_test_text(false, Some(ConnectionTestCode::SshConfigTimeout), "raw")
    else {
        panic!("AC-M6-20-2 (b) SshConfigTimeout must produce a message");
    };
    assert!(
        timeout.english().contains("Match exec"),
        "AC-M6-20-2 (b) timeout mentions Match exec"
    );
    assert!(
        de.get(timeout.msgid)
            .is_some_and(|t| t.contains("Match exec")),
        "AC-M6-20-2 (b) German timeout mentions Match exec"
    );

    let raw = "subprocess ssh: subsystem request failed on channel 0";
    let UiText::Message(sftp) =
        connection_test_text(false, Some(ConnectionTestCode::SftpUnavailable), raw)
    else {
        panic!("AC-M6-20-3 (a) SftpUnavailable must produce a message");
    };
    assert!(
        sftp.english().contains("Subsystem sftp"),
        "AC-M6-20-3 (a) English SftpUnavailable mentions Subsystem sftp"
    );
    assert!(
        de.get(sftp.msgid)
            .is_some_and(|t| t.contains("Subsystem sftp")),
        "AC-M6-20-3 (a) German SftpUnavailable mentions Subsystem sftp"
    );
    let UiText::Message(unreachable) =
        connection_test_text(false, Some(ConnectionTestCode::DestinationUnreachable), raw)
    else {
        panic!("DestinationUnreachable must produce a message");
    };
    assert_ne!(
        sftp.msgid, unreachable.msgid,
        "AC-M6-20-3 (b) distinct from DestinationUnreachable"
    );
    assert!(
        !sftp.english().contains(raw),
        "AC-M6-20-3 (b) restic raw text is not shown"
    );
}

/// AC-M6-21-1 (b): the SFTP not-writable text (DE and EN) mentions «nicht beschreibbar» /
/// «not writable» and hints that SFTP servers such as Synology show only shared folders
/// (`/<Freigabe>/…` instead of `/volume1/…`).
#[test]
fn ac_m6_21_1_b_sftp_not_writable_text_de_and_en() {
    use kestic_i18n::messages::sftp_not_writable_message;
    use kestic_test_support::po::{catalog, translations};
    use kestic_test_support::workspace::workspace_root;

    let de = translations(&catalog(&workspace_root()));
    let msg = sftp_not_writable_message();
    let en = msg.english();
    assert!(
        en.to_lowercase().contains("not writable"),
        "(b) EN missing 'not writable': {en}"
    );
    assert!(
        en.contains("Synology"),
        "(b) EN missing Synology hint: {en}"
    );
    assert!(
        en.contains("/<share>/") && en.contains("/volume1/"),
        "(b) EN missing path hint: {en}"
    );

    let de_text = de
        .get(msg.msgid)
        .unwrap_or_else(|| panic!("(b) missing msgid in po/de/kestic.po: {:?}", msg.msgid));
    assert!(
        de_text.contains("nicht beschreibbar"),
        "(b) DE missing 'nicht beschreibbar': {de_text}"
    );
    assert!(
        de_text.contains("Synology") && de_text.contains("Freigaben"),
        "(b) DE missing Synology/Freigaben hint: {de_text}"
    );
    assert!(
        de_text.contains("/<Freigabe>/") && de_text.contains("/volume1/"),
        "(b) DE missing path hint: {de_text}"
    );
}

/// AC-M9-155-3: live error counts appear in `active_run_message`, `overall_subtitle`, and
/// `error_count_message` with singular/plural and leave `errors == 0` unchanged.
#[test]
fn ac_m9_155_3_active_run_and_subtitle_include_live_error_count() {
    use kestic_i18n::messages::error_count_message;

    assert_eq!(error_count_message(1).english(), "1 error");
    assert_eq!(error_count_message(3).english(), "3 errors");

    let mut failing = counts(OverallStatusKind::Error);
    failing.failed = 1;

    let backup_scan = ActiveRunInfo {
        name: "Docs",
        kind: RunKindCode::Backup,
        phase: RunProgressPhase::Scanning,
        percent_done: 0.0,
        errors: 0,
    };
    assert_eq!(
        active_run_message(&backup_scan).english(),
        "Docs: backing up · looking through files"
    );
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 1,
            ..backup_scan
        })
        .english(),
        "Docs: backing up · looking through files · 1 error"
    );
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 3,
            ..backup_scan
        })
        .english(),
        "Docs: backing up · looking through files · 3 errors"
    );
    assert_eq!(
        overall_subtitle(
            &failing,
            Some(&ActiveRunInfo {
                errors: 1,
                ..backup_scan
            })
        )
        .map(|m| m.english()),
        Some("Currently running: Docs · 1 error".to_string())
    );
    assert_eq!(
        overall_subtitle(
            &failing,
            Some(&ActiveRunInfo {
                errors: 3,
                ..backup_scan
            })
        )
        .map(|m| m.english()),
        Some("Currently running: Docs · 3 errors".to_string())
    );

    let backup_pct = ActiveRunInfo {
        phase: RunProgressPhase::ScanFinished,
        percent_done: 42.0,
        ..backup_scan
    };
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 1,
            ..backup_pct
        })
        .english(),
        "Docs: backing up · 42% · 1 error"
    );
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 3,
            ..backup_pct
        })
        .english(),
        "Docs: backing up · 42% · 3 errors"
    );
    assert_eq!(
        overall_subtitle(
            &failing,
            Some(&ActiveRunInfo {
                errors: 1,
                ..backup_pct
            })
        )
        .map(|m| m.english()),
        Some("Currently running: Docs (42%) · 1 error".to_string())
    );
    assert_eq!(
        overall_subtitle(
            &failing,
            Some(&ActiveRunInfo {
                errors: 3,
                ..backup_pct
            })
        )
        .map(|m| m.english()),
        Some("Currently running: Docs (42%) · 3 errors".to_string())
    );

    let restore_scan = ActiveRunInfo {
        name: "Home",
        kind: RunKindCode::Restore,
        phase: RunProgressPhase::Scanning,
        percent_done: 0.0,
        errors: 0,
    };
    assert_eq!(
        active_run_message(&restore_scan).english(),
        "Home: restoring"
    );
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 1,
            ..restore_scan
        })
        .english(),
        "Home: restoring · 1 error"
    );
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 3,
            ..restore_scan
        })
        .english(),
        "Home: restoring · 3 errors"
    );

    let restore_pct = ActiveRunInfo {
        phase: RunProgressPhase::ScanFinished,
        percent_done: 12.0,
        ..restore_scan
    };
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 1,
            ..restore_pct
        })
        .english(),
        "Home: restoring · 12% · 1 error"
    );
    assert_eq!(
        active_run_message(&ActiveRunInfo {
            errors: 3,
            ..restore_pct
        })
        .english(),
        "Home: restoring · 12% · 3 errors"
    );
}

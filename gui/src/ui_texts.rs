// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! GUI texts that more than one page or Rust module shows. Each msgid is written only here:
//! QML asks for it by code (`Texts.label("close")`, `Texts.labelArgs("…", [a, b])`), Rust by
//! variant (`GuiText::Close.text()`). Texts that the tray shows too live in
//! `kestic_i18n::messages::Label`.

use crate::i18n::i18np;
use kestic_i18n::messages::{Message, i18n_noop};

macro_rules! gui_texts {
    ($($variant:ident = $code:literal => $msgid:expr,)+) => {
        /// A GUI text used in more than one place.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum GuiText {
            $($variant,)+
        }

        impl GuiText {
            const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// Code used by QML.
            fn code(self) -> &'static str {
                match self {
                    $(Self::$variant => $code,)+
                }
            }

            /// English msgid in `po/de/kestic.po`.
            fn msgid(self) -> &'static str {
                match self {
                    $(Self::$variant => $msgid,)+
                }
            }
        }
    };
}

gui_texts! {
    // Actions
    AddressCopied = "address_copied" => i18n_noop("Address copied"),
    Back = "back" => i18n_noop("Back"),
    BackUpNowAnyway = "back_up_now_anyway" => i18n_noop("Back Up Now Anyway"),
    Cancel = "cancel" => i18n_noop("Cancel"),
    CheckAgain = "check_again" => i18n_noop("Check Again"),
    NoRemovableDrive = "no_removable_drive" => i18n_noop("No removable drive is plugged in."),
    CheckConnection = "check_connection" => i18n_noop("Check Connection"),
    Choose = "choose" => i18n_noop("Choose…"),
    Close = "close" => i18n_noop("Close"),
    Copy = "copy" => i18n_noop("Copy"),
    CreateKitEllipsis = "create_kit_ellipsis" => i18n_noop("Create Kit…"),
    Exclude = "exclude" => i18n_noop("Exclude"),
    Handbook = "handbook" => i18n_noop("Handbook"),
    Help = "help" => i18n_noop("Help"),
    HideDetails = "hide_details" => i18n_noop("Hide Details"),
    Keep = "keep" => i18n_noop("Keep"),
    Later = "later" => i18n_noop("Later"),
    Next = "next" => i18n_noop("Next"),
    OpenExcludeRules = "open_exclude_rules" => i18n_noop("Open Exclude Rules…"),
    OnlyThisFileSystem = "only_this_file_system" => i18n_noop("Only this file system"),
    NeedsAttention = "needs_attention" => i18n_noop("needs attention"),
    Preview = "preview" => i18n_noop("Preview"),
    PreviewCouldNotBeStarted = "preview_could_not_be_started" => i18n_noop("Preview could not be started."),
    PreviewFailed = "preview_failed" => i18n_noop("Preview failed."),
    PreviewWhatWouldBeBackedUp = "preview_what_would_be_backed_up" => i18n_noop("Preview: What Would Be Backed Up?"),
    Remove = "remove" => i18n_noop("Remove"),
    RemoveOldKey = "remove_old_key" => i18n_noop("Remove Old Key"),
    OldKeyRemoved = "old_key_removed" => i18n_noop("Old key removed"),
    RemoveFromKesticEllipsis = "remove_from_kestic_ellipsis" => i18n_noop("Remove from Kestic…"),
    RenameEllipsis = "rename_ellipsis" => i18n_noop("Rename…"),
    Resume = "resume" => i18n_noop("Resume"),
    Refresh = "refresh" => i18n_noop("Refresh"),
    Save = "save" => i18n_noop("Save"),
    SaveAsFile = "save_as_file" => i18n_noop("Save as File…"),
    TextFilesFilter = "text_files_filter" => i18n_noop("Text files (*.txt)"),
    Settings = "settings" => i18n_noop("Settings"),
    ShowCommand = "show_command" => i18n_noop("Show Command"),
    OpenFolder = "open_folder" => i18n_noop("Open Folder"),
    OpenInFolder = "open_in_folder" => i18n_noop("Open in Folder"),
    MountAsFolder = "mount_as_folder" => i18n_noop("Mount as Folder…"),
    UnlockEllipsis = "unlock_ellipsis" => i18n_noop("Unlock…"),
    SetUpFirstBackup = "set_up_first_backup" => i18n_noop("Set Up First Backup"),
    SetUpFirstBackupEllipsis = "set_up_first_backup_ellipsis" => i18n_noop("Set Up First Backup…"),
    NewBackup = "new_backup" => i18n_noop("New Backup"),
    AddNewDestination = "add_new_destination" => i18n_noop("Add New Destination"),
    AddNewDestinationEllipsis = "add_new_destination_ellipsis" => i18n_noop("Add New Destination…"),
    ChooseSourceFolderTitle = "choose_source_folder_title" => i18n_noop("Choose Source Folder"),
    ChooseSourceFolder = "choose_source_folder" => i18n_noop("Choose source folder"),
    ClearSelection = "clear_selection" => i18n_noop("Clear Selection"),
    TakeBackupsOver = "take_backups_over" => i18n_noop("Take Backups Over"),
    TestRecoveryKit = "test_recovery_kit" => i18n_noop("Test Recovery Kit"),
    TestRecoveryKitEllipsis = "test_recovery_kit_ellipsis" => i18n_noop("Test Recovery Kit…"),

    // Areas and sections
    AboutKestic = "about_kestic" => i18n_noop("About Kestic"),
    Overview = "overview" => i18n_noop("Overview"),
    Snapshots = "snapshots" => i18n_noop("Snapshots"),
    RestoreEllipsis = "restore_ellipsis" => i18n_noop("Restore…"),
    Backups = "backups" => i18n_noop("Backups"),
    Destinations = "destinations" => i18n_noop("Destinations"),
    History = "history" => i18n_noop("History"),
    Source = "source" => i18n_noop("Source"),
    Destination = "destination" => i18n_noop("Destination"),
    Schedule = "schedule" => i18n_noop("Schedule"),
    Retention = "retention" => i18n_noop("Retention"),
    RunConditions = "run_conditions" => i18n_noop("Run conditions"),
    Maintenance = "maintenance" => i18n_noop("Maintenance"),
    RunMaintenanceNowEllipsis = "run_maintenance_now_ellipsis" => i18n_noop("Run Maintenance Now…"),
    CleanUpAndVerifySummary = "clean_up_and_verify_summary" => i18n_noop("Clean up: %1 · Verify: %2"),
    ExcludeRules = "exclude_rules" => i18n_noop("Exclude Rules"),
    Summary = "summary" => i18n_noop("Summary"),
    DestinationType = "destination_type" => i18n_noop("Destination Type"),
    DestinationDetails = "destination_details" => i18n_noop("Destination Details"),
    RecoveryKit = "recovery_kit" => i18n_noop("Recovery Kit"),
    PasswordAndRecoveryKit = "password_and_recovery_kit" => i18n_noop("Password and Recovery Kit"),
    DownloadRestic = "download_restic" => i18n_noop("Download restic"),
    ResticExplainMinimum = "restic_explain_minimum" => i18n_noop(
        "Kestic needs restic %1 or newer: older versions do not report errors and check results in a form Kestic can read.",
    ),
    WelcomeResticNeeded = "welcome_restic_needed" => i18n_noop(
        "Kestic needs the helper program restic in version 0.18 or newer.",
    ),

    // Field labels
    Name = "name" => i18n_noop("Name"),
    NameLabel = "name_label" => i18n_noop("Name:"),
    RequiredNameLabel = "required_name_label" => i18n_noop("Name*:"),
    UsernameLabel = "username_label" => i18n_noop("Username:"),
    StatusLabel = "status_label" => i18n_noop("Status:"),
    ServerLabel = "server_label" => i18n_noop("Server:"),
    FrequencyLabel = "frequency_label" => i18n_noop("Frequency:"),
    TimeLabel = "time_label" => i18n_noop("Time:"),
    BackupPassword = "backup_password" => i18n_noop("Backup password"),
    RequiredBackupPasswordLabel = "required_backup_password_label" => i18n_noop("Backup password*:"),
    RepeatPasswordLabel = "repeat_password_label" => i18n_noop("Repeat password*:"),
    RepeatBackupPassword = "repeat_backup_password" => i18n_noop("Repeat backup password"),
    PasswordsDoNotMatch = "passwords_do_not_match" => i18n_noop("Passwords do not match."),
    AddFolderEllipsis = "add_folder_ellipsis" => i18n_noop("Add Folder…"),
    SourceFolderPath = "source_folder_path" => i18n_noop("Source folder path"),
    ExcludeTrash = "exclude_trash" => i18n_noop("Exclude trash folders"),
    ExcludeRulesSyntax = "exclude_rules_syntax" => i18n_noop("Exclude rules in restic syntax"),
    Filter = "filter" => i18n_noop("Filter"),
    SearchFileOrFolder = "search_file_or_folder" => i18n_noop("Search for a file or folder"),

    // Values
    All = "all" => i18n_noop("All"),
    None = "none" => i18n_noop("None"),
    Drive = "drive" => i18n_noop("Drive"),
    DriveWithLabel = "drive_with_label" => i18n_noop("Drive (%1)"),
    RestServer = "rest_server" => i18n_noop("REST Server"),
    Sftp = "sftp" => i18n_noop("SFTP"),
    S3Compatible = "s3_compatible" => i18n_noop("S3-Compatible Storage"),
    BackblazeB2 = "backblaze_b2" => i18n_noop("Backblaze B2"),
    Azure = "azure" => i18n_noop("Azure"),
    GoogleCloud = "google_cloud" => i18n_noop("Google Cloud"),
    Swift = "swift" => i18n_noop("Swift"),
    Rclone = "rclone" => i18n_noop("rclone"),
    ManualOnly = "manual_only" => i18n_noop("Manual only"),
    DeletedBackup = "deleted_backup" => i18n_noop("Deleted backup"),
    BackupNotConfiguredHere = "backup_not_configured_here" => i18n_noop("Backup not configured here"),
    BackupColon = "backup_colon" => i18n_noop("Backup: %1"),
    DestinationColon = "destination_colon" => i18n_noop("Destination: %1"),
    FolderColon = "folder_colon" => i18n_noop("Folder: %1"),
    MetadataPending = "metadata_pending" => i18n_noop("Metadata pending"),
    MetadataPendingDetail = "metadata_pending_detail" => i18n_noop("Metadata pending: backup description will be saved on next contact"),
    Interrupted = "interrupted" => i18n_noop("Interrupted"),
    NoRunsYet = "no_runs_yet" => i18n_noop("No runs yet"),
    Daily = "daily" => i18n_noop("Daily"),
    PresetStandard = "preset_standard" => i18n_noop("Standard"),
    PresetEconomical = "preset_economical" => i18n_noop("Economical"),
    PresetLong = "preset_long" => i18n_noop("Long"),
    Monday = "monday" => i18n_noop("Monday"),
    Tuesday = "tuesday" => i18n_noop("Tuesday"),
    Wednesday = "wednesday" => i18n_noop("Wednesday"),
    Thursday = "thursday" => i18n_noop("Thursday"),
    Friday = "friday" => i18n_noop("Friday"),
    Saturday = "saturday" => i18n_noop("Saturday"),
    Sunday = "sunday" => i18n_noop("Sunday"),
    Mon = "mon" => i18n_noop("Mon"),
    Tue = "tue" => i18n_noop("Tue"),
    Wed = "wed" => i18n_noop("Wed"),
    Thu = "thu" => i18n_noop("Thu"),
    Fri = "fri" => i18n_noop("Fri"),
    Sat = "sat" => i18n_noop("Sat"),
    Sun = "sun" => i18n_noop("Sun"),
    TwoParts = "two_parts" => i18n_noop("%1 · %2"),
    AsOf = "as_of" => i18n_noop("As of: %1"),
    Warning = "warning" => i18n_noop("Warning"),
    Removed = "removed" => i18n_noop("Removed"),
    Size = "size" => i18n_noop("Size"),
    CleanUp = "clean_up" => i18n_noop("Clean Up"),
    WhatYouNeed = "what_you_need" => i18n_noop("What you need:"),
    NeedSftp = "need_sftp" => i18n_noop("An SSH key on the server."),
    NeedRclone = "need_rclone" => i18n_noop("A remote created in the terminal with ‘rclone config’."),
    NeedProvider = "need_provider" => i18n_noop("The access data of your provider."),
    SeeManual = "see_manual" => i18n_noop("More in the manual."),
    HostKeyWhere = "host_key_where" => i18n_noop("The operator of the server, or the NAS interface under SSH, shows the fingerprint."),
    CleanUpExpert = "clean_up_expert" => i18n_noop("Clean Up (prune)"),
    VerifyExpert = "verify_expert" => i18n_noop("Verify (check)"),
    ExpertModeDefinition = "expert_mode_definition" => i18n_noop("restic syntax, restic terms, IDs and tags, expert options"),
    ExpertModeShows = "expert_mode_shows" => i18n_noop("Expert mode shows: %1."),
    ExpertModeAsk = "expert_mode_ask" => i18n_noop("Expert mode shows: %1. You can turn it off at any time in Settings (menu at the top right)."),
    SourceLabel = "source_label" => i18n_noop("Source:"),
    ResticAutomatic = "restic_automatic" => i18n_noop("Automatic"),
    ResticSystem = "restic_system" => i18n_noop("System"),
    ResticAppManaged = "restic_app_managed" => i18n_noop("Managed by Kestic"),
    ExcludeLintIneffectiveNegation = "exclude_lint_ineffective_negation" => i18n_noop("Line %1: ‘%2’ has no effect because ‘%3’ excludes the folder itself. Use ‘%4’ instead."),
    ExcludeLintMissingEnvPrefix = "exclude_lint_missing_env_prefix" => i18n_noop("Line %1: ‘%2’ has no effect because ‘%3’ is missing a ‘$’ prefix. Use ‘%4’ instead."),
    ExcludeLintDuplicateRule = "exclude_lint_duplicate_rule" => i18n_noop("Line %1: ‘%2’ is redundant because it is already covered by ‘%3’."),
    ResticCustom = "restic_custom" => i18n_noop("Custom path"),
    EarlierSnapshotsOn = "earlier_snapshots_on" => i18n_noop("Earlier snapshots on ‘%1’"),
    Loading = "loading" => i18n_noop("Loading…"),
    LoadingSnapshots = "loading_snapshots" => i18n_noop("Loading snapshots…"),
    CheckOtherSnapshots = "check_other_snapshots" => i18n_noop("Check destinations for other snapshots"),
    CheckOtherSnapshotsSubtitle = "check_other_snapshots_subtitle" => i18n_noop("Unassigned, orphaned, or other computers’ backups"),
    NoEntriesMatchFilter = "no_entries_match_filter" => i18n_noop("No entries match the filter."),
    NoSnapshotsYet = "no_snapshots_yet" => i18n_noop("No snapshots yet. The first backup is still pending."),

    // Messages
    SaveChangesQuestion = "save_changes_question" => i18n_noop("Save changes?"),
    FillRequiredFields = "fill_required_fields" => i18n_noop("Please fill in all required fields."),
    DestinationSaved = "destination_saved" => i18n_noop("Destination saved"),
    CommandCopied = "command_copied" => i18n_noop("Command copied to clipboard"),
    NothingCreatedYet = "nothing_created_yet" => i18n_noop("No repository or configuration has been created yet."),
    RemoveFromKesticQuestion = "remove_from_kestic_question" => i18n_noop("Remove ‘%1’ from Kestic?"),
    WhenDriveConnected = "when_drive_connected" => i18n_noop("When drive is connected"),
    DriveNotPluggedIn = "drive_not_plugged_in" => i18n_noop("Drive not plugged in"),
    SafelyRemoveThisDrive = "safely_remove_this_drive" => i18n_noop("Safely remove this drive"),
    SourceOverlap = "source_overlap" => i18n_noop("This source overlaps with backup ‘%1’ (%2) on the same destination. Some files may be saved twice or with other exclude rules."),
    SourceContainsRepo = "source_contains_repo" => i18n_noop("This source contains the repository of destination ‘%1’. Exclude it so you do not back up a repository into another."),
}

impl GuiText {
    /// Parses a QML code; `None` for unknown codes.
    pub(crate) fn parse(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|t| t.code() == code)
    }

    /// The text in the GUI language.
    pub(crate) fn text(self) -> String {
        self.with_args(&[])
    }

    /// The text in the GUI language with `%1`, `%2`, … filled from `args`.
    pub(crate) fn with_args(self, args: &[&str]) -> String {
        crate::i18n::tr(&Message::with_args(self.msgid(), args))
    }
}

/// «n snapshots».
pub(crate) fn snapshot_count_text(count: u64) -> String {
    i18np("%1 snapshot", "%1 snapshots", count, &[])
}

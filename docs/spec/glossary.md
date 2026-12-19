# Glossary

Binding terms for UI, spec, and code. Do not use: "Profil", "Job", "Ignore", "Advanced-Modus" (or "Profile", "Job", "Ignore" as rule/file/list, "Advanced mode").

| UI (DE) | UI (EN) | Code | restic |
| --- | --- | --- | --- |
| Ziel | Destination | `Destination` | Repository |
| Backup | Backup | `Backup` | Snapshot series, identified by tag `kestic:<backup-id>` |
| Quelle | Source | `Source` | Backup path |
| Ausschluss-Regeln | Exclude rules | `ExcludeRules` | `--exclude`, `--iexclude`, `--exclude-file`, `--exclude-caches`, `--exclude-if-present`, `--exclude-larger-than`, `--one-file-system` |
| Zeitplan | Schedule | `Schedule` | – |
| Laufbedingungen | Run conditions | `RunConditions` | – |
| Aufbewahrung | Retention | `RetentionPolicy` | `forget --keep-*` |
| Wartung | Maintenance | `maintenance`, `RunKind::Maintenance`, `MaintenanceSchedule` | `prune`, `check` |
| Lauf | Run | `Run` | a restic invocation or sequence (backup → forget) |
| Snapshot | Snapshot | `ResticSnapshot`, `SnapshotId` | Snapshot (also name of the second main navigation area; contains browse, search, compare, restore, and delete) |
| Wiederherstellen | Restore | `RunKind::Restore` | `restore`: retrieve files or folders from a snapshot; default target is a new folder, original location and non-empty folder only with preview (F5) |
| Vorschau | Preview | `SnapshotQueryKind::RestorePreview` | `restore --dry-run`: shows before restoring which files would be new, overwritten, not overwritten, or unchanged; changes nothing. For the default target (new, empty folder) no `restore --dry-run` runs; the preview only provides the target suggestion and check |
| Vergleichen | Compare | `SnapshotQueryKind::Diff` | `diff`: differences between two snapshots (FR-07) |
| Wiederherstellungs-Kit | Recovery kit | `keys::recovery_kit`, `RecoveryKitState`, `ActiveRecoveryKit` | additional key (`key add`) |
| Hintergrunddienst | Background service | `daemon` | – |
| einrichten | Configure / Set up | – | – (only for Kestic's own settings: «Kestic einrichten…» / "Configure Kestic…", «Tastenkürzel einrichten…» / "Configure Shortcuts…"; backups and destinations are **created** / **added**: «Erstes Backup anlegen» / "Create First Backup", «Noch keine Ziele angelegt» / "No destinations added yet") |
| Übersicht | Overview | – (Screen) | – |
| Verlauf | History | `RunHistory` | – (run history, FR-18) |
| Aufräumen | Clean up | `MaintenanceSchedule::prune` | `prune` |
| Prüfen | Verify | `MaintenanceSchedule::check` | `check` |
| Nicht zugeordnet | Unassigned | – | Snapshots without a unique Kestic tag (FR-36) |
| Wartet | Waiting | State `ausstehend` (`Pending`) | – (UI word for `Pending`) |
| Ausnahme | Exception | `ExcludeRule::Negated` | `!` negation in exclude rules |
| Entfernen | Remove | – | remove from Kestic configuration only; data in the destination remains (FR-56) |
| Löschen | Delete | – | destroy data in the destination (snapshots, FR-48 "Danger Zone") |
| Gefahrenbereich | Danger Zone | – | separated section for deletion (FR-48) |
| Sperre | Lock | – | restic lock (Exit 11, FR-19) |
| Dateien durchsehen (Suche) | Looking through files | `RunProgressPhase::Scanning` | Phase of a backup run in which restic is still discovering files (`seconds_remaining` absent); no percentage |
| Fortschrittsanzeige | Progress view | – | Entry in the Plasma notification area (FR-53) |
| Passwortspeicher | Password store | `SecretStore` | Secret Service / KWallet |
| Backup-Passwort | Backup password | – | Repository password for the backup (also called "everyday password" in key stories) |
| Gespeichertes Passwort | Saved password | `SecretKind::Repo` | Repository password kept by Kestic in the password store (not "stored password") |
| Systemabschnitt | System Tray | – | Plasma area for status icons (StatusNotifierItem) where the Kestic tray entry appears |
| Expertenmodus | Expert mode | `expert_mode` | – (a single toggle; in-place presentation; E16, K2). Sole definition quoted verbatim by glossary, K2, the confirmation prompt when enabling, and "Configure Kestic": "restic syntax, restic terms, IDs and tags, expert options" |
| Shell-Umgebung | Shell environment | `shell_environment` | `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND`, and a destination's backend variables as `export` lines after a comment line (for a separate, new terminal session) and an `unset` line for the variables Kestic clears for all destination types; secrets via `kestic secret get` (FR-34, NFR-02) |
| Metadaten-Snapshot | Metadata snapshot | `meta_snapshot`, `MetaDocument`, `RunKind::Meta` | Snapshot with tag `kestic-meta:<backup-id>` (E10, FR-49) |
| Übernehmen | Take over | `adopt`, `AdoptionCandidate`, `Backup::adopted_from` | `tag --remove … --add …` (take over a known backup from another machine, FR-49) |
| überfällig | overdue | `is_overdue` | – (missed two schedule slots without a successful run; count configurable) |
| verwaist | orphaned | – | Snapshots with tag `kestic:<id>` whose backup ID appears neither in the config nor in a metadata snapshot of the destination (FR-49) |
| Lauf-Arten | Run kinds | `RunKind` (sole identifier in code; UI words: Backup, Maintenance, Restore, Metadata) | `Backup` (backup → forget), `Maintenance` (pending forget → prune → check), `Restore`, `Meta` (metadata snapshot); rules [domain-model.md](domain-model.md) (P38) |
| Wartungslauf | Maintenance run | `Run` (kind `Maintenance`) | Run on a destination: pending `forget` → `prune` → `check` |
| restic-Quelle | restic source | `ResticProvider` | – (Automatic / System / Managed by Kestic / Custom path; "Automatic" = system restic ≥ 0.18.0, otherwise the one managed by Kestic) |
| Von Kestic verwaltet | Managed by Kestic | `ResticProvider::AppManaged` | official restic release that Kestic stores and updates under `~/.local/share/kestic/` (also called "app-managed" in the spec) |

# GUI Subpages

Part of [index.md](index.md) (§8). Normative status, reference dataset (§0.2), and notation (§0.3): [index.md](index.md). Images are mockups, not normative. Subpages show the breadcrumb instead of a title (§4.1).

## 8. Detail and Subpages

### 8.1 Edit Maintenance (FR-45, FR-11, F11, P10, P15)

![maintenance light](assets/kestic-maintenance-light.png)

Layout, breadcrumb "Destinations › NAS › Maintenance", action `[Save]`:
- Section **Clean up** (removes data no longer needed): Frequency `[Weekly ▾]` · Day `[Sunday ▾]` · at `[12:00]`.
- Section **Verify** (checks integrity): Frequency `[Monthly ▾]` · on `[first Sunday ▾]` · at `[12:00]`.
- Section **Unassigned Snapshots** (`AC-M8-547-6`): opt-in switch **Automatic retention:** (*Also clean up unassigned snapshots*, off by default) with warning notice, preset selector (`Standard` / `Economical` / `Keep last 5 snapshots`), and optional tag filter.
- Note "Maintenance runs only on AC power, on an unmetered connection, and when no backup is running on this destination."

Rules:
- Defaults P15. **Confirmation** (P10, NFR-08): when enabling or changing the clean-up schedule, one-time `Kirigami.Dialog` (`pruneConfirmDialog`, title "Confirm Clean Up Schedule") explains *"Cleaning up deletes data on the destination that no snapshot uses anymore. Deleted data cannot be restored."* and runs `PreviewDestinationMaintenance` (`prune --dry-run --no-lock`, showing data blocks to remove/keep and space to free), with `[Show Command]`, `[Save Maintenance Schedule]`, and `[Cancel]` (default focus).
- Manual `"Run Maintenance Now…"` (and `"Apply Retention Now…"`) uses its own dedicated `RunMaintenanceDialog` (§7.7, `AC-M15-747-1`), also running `PreviewDestinationMaintenance` with `[Show Command]`, `[Run Maintenance]`, and `[Cancel]` (default focus).

### 8.2 Recovery Kit (FR-35, F8, P25–P26)

![kit light](assets/kestic-kit-light.png)

Page "Recovery Kit": status line "Kit present · created on 2026-11-01 · Key ID 4f2a9c…"; last-tested line "Last tested on ‹date›" or "Not tested yet"; explanation "With the kit, data can be read even without this device and without the everyday password. Kestic does not store the kit passphrase."; `[Test Recovery Kit…]`; `[Regenerate Kit…]` with "Creates a new kit; the previous one becomes invalid afterwards."

- Without kit: `PlaceholderMessage` "No recovery kit" + `[Create Kit…]`.
- When a periodic reminder is due (`#478`), an `InlineMessage` (`Information`) "Still have your recovery kit handy? Test it now." offers `[Test Recovery Kit…]` and `[Later]` (30-day client-side snooze per key ID).
- "Test Recovery Kit…" requires only an active kit and a usable daemon (enabled even when the password store is locked or the saved password is rejected on a local destination). The verification dialog uses `Kirigami.PasswordField` (cleared on open, cancel, `Esc`, close, and completion; no QML passphrase property), locks inputs/close while running, and shows outcomes (`matched`, `other_key`, `wrong_password`, `error`) as plain text (`Text.PlainText`).
- "Create/Regenerate Kit" requires repo access (`key add`): disabled with visible reason if the destination is unreachable ("Make destination reachable first"), the password store is locked (§6.1, "Unlock password store first"), or the saved password does not match ("Update saved password first", §8.4); applies identically in Overview and tray.
- "Create Kit…" / "Regenerate Kit…" → linear flow: (1) explanation, (2) show kit (address, passphrase in monospace, note F8), `[Save as File…]` (printing post-MVP, FR-35, [nach-mvp.md](../milestones/nach-mvp.md)) (saving inside a backup source shows a clear warning) and required checkbox "Recovery kit stored safely"; `[Activate Kit]` (active only after checkbox) runs `key add` (when regenerating, followed by `key remove` of the old one), (3) result. If it fails, the old kit stays valid (P26) and the message says so.

### 8.3 Take Over Backups (FR-49, E13, P20)

![adopt light](assets/kestic-adopt-light.png)

Layout, breadcrumb "Destinations › NAS › Take Over Backups", action `[Take Over Selected]`:
- Intro "Kestic found backups on this destination that are not configured on this computer."
- Per backup: checkbox, name, "Source ‹old› → ‹new›", "last snapshot n days ago from computer ‹host›". Example: `[✓]` Documents · `/home/owner/Documents → /home/user/Documents` · 2 days ago from "notebook-alt", with warning "Newer than 7 days and from another computer: taking over means the other computer should no longer run this backup."; `[ ]` Music · `/home/owner/Music → /home/user/Music` · 40 days ago from "notebook-alt".
- Line "Orphaned: 2 backups without description – browsable under 'Snapshots › Orphaned'."

Rules: Taken-over backups receive a new ID, their snapshots switch to it (FR-49); an already taken-over backup no longer appears; the source is mapped to the user's home folder if applicable (e.g. `/home/<new>/…`, F6) and shown before taking over. Empty: "No other backups on this destination".

### 8.4 Update Saved Password (FR-37 Exit 12, FR-57)

![dialogs a light](assets/kestic-dialogs-a-light.png)

`Kirigami.Dialog` "Update Saved Password": explanation gated on `passwordRejected` (`AC-M19-844-4`) — when rejected: "The saved password for ‘S3’ does not match. Here you only change the saved password, not the password of the destination."; otherwise: "Updates the password Kestic has saved for ‘S3’, for example if it was changed on another computer. The password of the destination itself is not changed by this." · password field · `[Verify and Save]` (verifies against the repo, saves only on success). Separate from "Change Repository Password…" (`FR-41a`, `#386`).

### 8.5 Release Lock (FR-19, P16)

`PromptDialog` "Release Lock?": "An interrupted run has locked the destination 'NAS'. While the lock remains, no backups are possible." `[Release Lock]` `[Cancel]`.

### 8.6 Export as Script (FR-24, F16, P30; post-MVP)

`Kirigami.Dialog` "Export Configuration as Script": backup selection (checkboxes, default all) · note "The script contains no passwords; it prompts for them when executed. It backs up and cleans up according to retention, without Kestic." · `[Save As…]` (system file dialog).

### 8.7 SFTP: Unknown Host Key (P24)

`PromptDialog` "Trust This Server?": server, key type, fingerprint (SHA256, monospace), "Compare the fingerprint with the server's. Afterwards Kestic remembers the server." "The fingerprint is shown by the server operator or the NAS interface under SSH." `[Trust Server]` `[Cancel]`. Kestic stores the key only in its own file (`~/.local/share/kestic/known_hosts`), never in `~/.ssh/known_hosts`.

If the key of a known server has changed: no dialog, instead `InlineMessage` (Error) "The server identifies itself differently than before. This could be an attack. Ask the server operator." with the file containing the old entry as detail (AC-M5-01-7). If the old entry is only in Kestic's own file, the message carries the action `[Reconfirm Key…]`; otherwise Kestic does not offer to accept it. The action opens a `PromptDialog` "Accept the server's new key?": at the top the warning (`InlineMessage`, Warning) "Confirm only if you know why the key changed. Otherwise ask the server operator."; server, stored key (type), stored fingerprint, new key (type), new fingerprint (SHA256, monospace, selectable); "Kestic replaces only this server's stored key, and only in its own known_hosts file." and the hint where to find the fingerprint. `[Accept New Key]` `[Cancel]` (default, has focus; Return does not accept). Afterwards the form tests again (AC-M6-62-5).

### 8.8 Assign Backup to Another Destination (FR-56, M1-S22)

![reassign light](assets/kestic-reassign-light.png)

Entry: Backup Detail › Settings › "Destination". Breadcrumb "Backups › Home folder › Destination", action `[Switch Destination…]` (active only when another destination is selected):
- Section **Current destination:** NAS · REST Server · 46 snapshots, with status icon.
- Section **Choose another destination:** `ListView` with single selection, **without preselection** (arbitrarily many destinations, therefore no radios): USB-Disk · Drive · not plugged in; S3 · saved password does not match; below it `[+ Add New Destination…]` (→ §9.3, then back).

Rules:
- `[Switch Destination…]` → `PromptDialog` "Back up 'Home folder' to 'USB-Disk'?": "The snapshot series starts anew on 'USB-Disk'; the next backup will back up everything again. The 46 snapshots remain on 'NAS' and can still be restored from there." `[Cancel]` (default) `[Switch Destination]`.
- Old snapshots and metadata snapshots remain in the old repo; FR-49 offers them there for taking over (FR-56).
- **Restoring afterwards (FR-56, AC-M1-22-4):** As long as the old destination is configured in Kestic, the backup's snapshot list shows an additional section "Earlier Snapshots on 'NAS'"; once removed, they are only reachable via "Add Destination" + "Take over backups from this destination".
- Destination unreachable or not plugged in: switch allowed; status afterwards "Waiting: destination unreachable" or "Waiting: source unavailable" (§6.3). Saved via `UpdateBackup` (F14).
- A destination can only be removed once no backup points to it (FR-56); the disabled entry "Remove Destination…" states the path in its tooltip and in a line below: "First remove backups from Kestic or assign them to another destination".

### 8.9 Edit Connection (FR-01, FR-56)

![edit destination light](assets/kestic-edit-destination-light.png)

Form as in wizard step 3 (§9.1), per destination type. `[Save]` (= `UpdateDestination`, F14) is active only once `[Test Connection]` has succeeded after the last change.

| Destination type | Fields (required in bold) | Validation before "Test Connection" |
| --- | --- | --- |
| Local / Folder | Name, **Path** (folder picker) | path exists, writable, not inside a backup source |
| Drive | Name, **Path**; Drive (label, FS-UUID) display only | same as Local; drive plugged in |
| SFTP | Name, **Host**, Port (22), **User**, **Path**; Auth: SSH key/agent (note on `ssh-copy-id`) | host resolvable; host key (§8.7) |
| REST Server | Name, **Address** (`https://…`), User, Server password | URL scheme `http(s)`; for `http` notice "unencrypted connection" |
| S3-compatible | Name, **Endpoint**, **Bucket**, Path, Region, **Access Key**, **Secret Key** | bucket name valid |
| Generic | Name, **Repository URL** (`b2:`, `azure:`, `gs:`, `swift:`, `rclone:`), Environment variables (Name, Value, "Secret" switch, P22) | known scheme; secret values only in password store |

The saved repo password is not changed here; *Connect existing repository* shows **Update Saved Password…** in place of the password field (§8.4, FR-57, `AC-M19-844-5`), while *Create new repository* keeps the password field.

- Check: reachable, credentials valid, repo password matches; then comparison of the repo ID (`restic cat config`, field `id`) with the destination's stored ID (FR-56, P42, AC-M5-05-5, -05-7):
  1. **Same repo ID** (new URL, new host or port, new path, moved or copied directory): save without prompt, everything continues.
  2. **Different repo ID:** `InlineMessage` (Error) "A different repository is at this address (ID …, expected …)." with both short IDs (eight characters each; without the suffix if no ID is known). `[Save]` remains disabled; action `[Add as New Destination…]` opens the "Add Destination" wizard prefilled with the entered values.

  A repo into which snapshots were transferred via `restic copy` has a new ID and counts as a different backup destination in the MVP; taking over such a repo arrives post-MVP with FR-14 ([nach-mvp.md](../milestones/nach-mvp.md)).
- **Repo password does not match at new location:** message "The repo password does not match." If the address is unchanged, add the line "Update saved password first" with link to §8.4; if the address changed, it is a different repo or the wrong address.
- Changed secrets (passwords, keys) are replaced in the password store only after a successful check.
- SFTP with new host → host key dialog (§8.7).
- Without connection (e.g. drive not plugged in) only the display name can be changed; notice "Make the destination reachable to change the connection".
- **Uniqueness per storage location:** Each normalized repository address (local path including symlink / `.` / `..` resolution or REST URL) may be used by at most **one** configured destination; creating, testing, or editing rejects a duplicate with reference to the existing destination.
- **New repository in empty folder (`init` on edit):** If the repository is missing at the configured location (e.g. after deleting the folder on disk), in "Edit Connection" via `Repository: [Connect Existing Repository | Create New Repository]` or the action button `[Create New Repository]` a new repository can be initialized directly on the existing destination (preserving `DestinationId`, backups, and saved passwords).

### 8.10 Source (FR-28, FR-29, FR-31, F10)

Subpage "Backups › ‹Backup› › Source", saved via `UpdateBackup`.

| Field | Content | Validation |
| --- | --- | --- |
| Folder | Path + `[Choose…]` (folder dialog, local paths only) | exists, readable; notice when nested with another source on the same destination (FR-31, notice only) |
| Type | "Folder" or "Drive ‹label›" – detected automatically (F10), display only | – |

- Changing source → `PromptDialog` "Change Source?": "The snapshot series will be kept; the next backup will read the new folder completely. Check exclude rules with absolute paths." `[Change Source]` `[Cancel]`.
- Drive not plugged in: display remains, `InlineMessage` (Information) "Drive ‹…› is not plugged in; the backup is waiting".

### 8.11 Show Full Configuration (FR-04)

Read-only. `FormLayout` with sections Source, Destination, Exclude Rules (all, including expert rules), Schedule, Run Conditions, Retention (each row with `›` to the matching edit page), and a read-only **Destination maintenance** status row (`"Retention pending: the destination was locked"` or `"Up to date"`, without `›` chevron) followed by `[Run Maintenance Now…]` (`fullConfigRunMaintenanceButton`, opening `RunMaintenanceDialog`, `AC-M15-747-1`) when `pendingForget` is true. Actions: `[Show Command]` (FR-34), `[Copy as Text]` (this backup's configuration as a TOML snippet without secrets).

### 8.12 Snapshot List and Snapshot Detail (FR-06, FR-07, FR-10)

- **List:** grouped by date (Today, Yesterday, This Week, Month); row: time, "n MB new", note "except n files that Kestic could not read" or "Retention not applied". Context menu: "Browse", "Compare with Previous" (disabled on oldest snapshot), "Restore…", "Copy Snapshot ID" (full ID, AC-M6-50-3). Section "Earlier Snapshots on ‹Destination›" after switching destinations (§8.8).
- **Detail = Browse** (§7.6): header with date, size, duration (only if restic includes it in the snapshot), host; in expert mode additionally snapshot ID and tags (AC-M6-50-2).
- Empty/loading/offline/error states per §6.5.

### 8.13 Log (Tab in Run Detail, FR-18)

Monospace, secrets already redacted (human-readable formatted log entries instead of raw restic JSON lines; raw JSON optional in expert mode; AC-M6-12-1, AC-M6-12-3). Toolbar: `Kirigami.SearchField`, filter `[All ▾]` (All · Warnings · Errors), `[Copy Log]`, `[Open Log File]` (default text editor). During a run the view auto-scrolls until the user scrolls up. Empty: "There is no log for this run" (e.g. after retention expires, F13).

### 8.14 Unassigned and Orphaned Snapshots (FR-36, FR-49, P20)

![restore select light](assets/kestic-restore-select-light.png)

Groups in the "Other Snapshots" section of the "From Which Backup?" list (§7.6), across all destinations: "Unassigned", "Orphaned", and, whenever present, "Backups Not Configured Here". Each group is a row like a backup (icon, name, count, `›`). Clicking opens the snapshot list on the right just like a backup: rows with `›` that lead to browsing (same restore rules as §7.6), no separate page and no "Browse" button per row. The list has a heading per destination (unassigned) or per backup ID (orphaned, not configured here); if two destinations share the same name, the heading also names the location. Row: date, host, paths, in expert mode tags, plus the note "Not managed by Kestic" or "Backup not configured here". The groups have no search field.

- **Unassigned:** snapshots without a unique Kestic tag (e.g. from an earlier script). P2: "Assign to a Backup…" (FR-44).
- **Orphaned** ([glossary.md](../glossary.md)): snapshots with tag `kestic:<id>` whose backup ID appears neither in the configuration nor in a metadata snapshot of the destination. Heading per backup: "Backup without description on 'Destination'", below it "n snapshots · last ‹date› from ‹host› · tag kestic:‹id›" (AC-M6-50-4).
- Empty: "No unassigned snapshots" or "No orphaned backups".

### 8.15 Forms in M1 (M1-S13, AC-M1-13-1)

M1 already builds the wizards in reduced form so structure and texts are not created twice. All wizards run full-window single-column without tab bar (`pageStack.layers`), never as an extra side column:

- **Add Destination (M1):** Destination Type (Local and REST only) → Destination Details with check (fields §8.9) → Backup Password (for new repo; skipped for "Connect Existing"). Kit (4b) comes with M6 (AC-M6-02-1).
- **Set Up First Backup / New Backup without existing destination (M1):** one continuous linear wizard without a nested sub-wizard: Source (§8.10) → Destination Type → Destination Details with check → Backup Password (for new repo) → Summary with exclude text field in restic syntax; destination and backup are created only on completion.
- **New Backup with existing destination (M1):** Source (§8.10) → Choose destination (or "Add New Destination…" on the same `layers` stack) → Summary with exclude text field in restic syntax (like expert section §7.3, without linter); simple editor, schedule, and retention arrive with M2/M3 (AC-M2-01-1, AC-M2-05-1, AC-M3-01-1), defaults until then.
- Editing in M1: Name (rename dialog), Source (§8.10), exclude text field, Connection (§8.9 for Local and REST; repo-ID check from M5, AC-M5-09-1).

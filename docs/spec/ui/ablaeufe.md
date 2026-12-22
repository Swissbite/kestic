# GUI Flows

Part of [index.md](index.md) (§9). Normative status, reference dataset (§0.2), and notation (§0.3): [index.md](index.md). Images are mockups, not normative.

## 9. Flows

### 9.1 "Set Up First Backup" Wizard (FR-38, [architecture.md](../architecture.md) ("Onboarding and Destination Types"))

![welcome light](assets/kestic-welcome-light.png)
![wizard 1 light](assets/kestic-wizard-1-light.png)
![wizard 2 light](assets/kestic-wizard-2-light.png)
![wizard light](assets/kestic-wizard-light.png)
![wizard 4a light](assets/kestic-wizard-4a-light.png)
![wizard 4b light](assets/kestic-wizard-4b-light.png)
![wizard 5 light](assets/kestic-wizard-5-light.png)

HIG allows a first-run wizard only for **mandatory** steps and without questions about optional settings. Destination, password, and kit are mandatory; everything optional appears as defaults in the summary (changeable, not required).

```mermaid
flowchart LR
  W["Welcome"] -->|Set Up First Backup| S1["1 Source"] --> S2["2 Destination Type"] --> S3["3 Destination Details + Check"]
  S3 -->|new repo| S4a["4a Password"] --> S4b["4b Recovery Kit"] --> S5["5 Summary"]
  S3 -->|"Repo exists (4a skipped)"| S4b
  S5 -->|"Back Up Now / Save, Back Up Later"| E["init + key add, save"]
  W -->|"Connect Existing Backup…"| N2["Destination Type"] --> N3["Details"] --> N4["Everyday Password or Kit Passphrase"] --> N5["Take Over Backups §8.3"] --> N6["if kit passphrase: new everyday password"] --> N7["Snapshots Area"]
```

**Welcome** (start view without configuration, centered): App icon (128 px) · "Welcome to Kestic" · "Kestic backs up your files regularly and encrypted to a drive, a server, or the cloud." · `[Set Up First Backup]` (primary action) · link "Connect Existing Backup…".

**Frame of each step** (linear page sequence in `pageStack`, full-window without tab bar, HIG): header bar with the wizard's name; "Step n of m" + progress bar (m per flow, see below); question as heading (`Heading`), e.g. "Where is the REST server located?"; form, e.g. address, username, server password, `[Test Connection]` with result next to it ("Reachable"); footer `[Cancel]` left, `[Back]` `[Next]` right. `[Next]` active only when valid; Enter = Next; Escape/Cancel prompts only if inputs have already been made.

| Step | Content | Details |
| --- | --- | --- |
| 1 Source | "What should be backed up?" – preselected "Home folder (~)", `[Choose Another Folder…]` | drive detection (F10): "Only backed up when plugged in" |
| 2 Destination type | List: icon, title, short description; sections "Ready" / "Needs Installation". If exactly one removable drive is plugged in, "External Drive" is preselected | "Needs Installation": explanation, package name, command `sudo apt install <package>` to copy, `[Check Again]`; `[Open in Discover]` (`appstream://`) only for packages with an AppStream component (not `rclone`, `openssh-client`) |
| 3 Destination details | Form per type (`FormLayout`, fields §8.9; label "Server password"), `[Test Connection]` | Preceding state check §6.1 (password store, restic). Detects "Repo exists" → "Connect Existing Destination" (verify password). SFTP host key → §8.7. Generic form: per environment variable switch "Secret", default on for `KEY`/`SECRET`/`TOKEN`/`PASS` (including `PASSWORD`)/`SAS`/`CREDENTIAL` (P22) |
| 4a Password | "This password encrypts the backup. Kestic remembers it in the password store." Fields "Backup password" + "Repeat" or `[Generate Strong Password]` | skipped when connecting an existing destination (password from step 3) |
| 4b Recovery kit | "Without this device or if you forget the password, you can only access your data with the kit." Show kit, `[Save as File…]` (printing post-MVP, FR-35, [nach-mvp.md](../milestones/nach-mvp.md)), required checkbox | passphrase generated locally (≥ 128 bits, P25), not yet in repo |
| 5 Summary | Source, destination, schedule (daily), excludes (cache folders, trash, Downloads folder, cache-tagged folders; P29), retention "7 daily, 4 weekly, 12 monthly", each with `[Change…]`; size estimate (dry-run in background) and expectation for first backup. If mount points lie below the source, the summary lists them as 'not backed up'; "This filesystem only" can be toggled off directly in the wizard as well as under presets. | primary action `[Back Up Now]`; secondary `[Save, Back Up Later]` |

**Destination type (Step 2) → Form (§8.9):**

| Card | Form | Note |
| --- | --- | --- |
| External Drive / USB | Drive | removable drive from UDisks2 |
| Folder / Other Drive | Local / Folder | if the folder is on a removable drive, the destination is managed as a drive |
| NAS / Server via SSH | SFTP | – |
| REST Server | REST Server | – |
| Cloud Storage | Subselection: S3-compatible → S3; Backblaze B2, Azure, Google Cloud, Swift → Generic with prefilled scheme | – |
| Cloud Services via rclone ("Needs Installation") | Generic with scheme `rclone:` and field "rclone remote" | selectable only after installing `rclone` |

**Step count per flow** (skipped steps do not count):

| Flow | Steps |
| --- | --- |
| Set Up First Backup | 5: Source · Destination Type · Destination Details · Password and Kit (4a, 4b; only 4b for existing repo) · Summary |
| New Backup (§9.2) | 3: Source · Destination · Summary |
| Add Destination (§9.3) | 4: Destination Type · Destination Details · Password · Kit (3 for existing repo) |
| Connect Existing Backup | 4: Destination Type · Details · Password or Kit Passphrase · Take Over Backups; 5 with kit passphrase (new everyday password) |

- **Only on completion** (Step 5) does Kestic create the repo (`init`) and recovery key (`key add` with the passphrase from 4b) and save password and configuration. Cancelling earlier leaves nothing in the destination. If `key add` fails on completion, Kestic retries with the **same** passphrase (kit remains valid) and otherwise clearly reports that the kit is not active yet (destination detail shows "Kit missing").
- **New computer** ("Connect Existing Backup…", FR-39, FR-49, F7): Destination Type → Details → Everyday Password **or** Kit Passphrase → Take Over Backups (§8.3) → if kit passphrase, new everyday password (F7) and offer to remove the old one → "Snapshots" area.

### 9.2 "New Backup" Wizard (FR-28, FR-31)

![newbackup light](assets/kestic-newbackup-light.png)

Linear page sequence, full-window without tab bar (like all wizards): (1) Choose source · (2) Destination: list of existing destinations (preselected: the only or most recently used one) + "Add New Destination…" (→ §9.3, then back) · (3) Summary with defaults as in §9.1 step 5 and name (default: folder name). If mount points lie below the source, the summary lists them as 'not backed up'; "This filesystem only" can be toggled off directly in the wizard as well as under presets. Nested source on the same destination (FR-31) → `InlineMessage` (Warning) in step 1 or 3, notice only. Completion `[Back Up Now]` / `[Save, Back Up Later]`.

### 9.3 "Add Destination" Wizard (FR-01, FR-15, FR-35)

= Steps 2, 3, 4a, 4b from §9.1 ending with `[Save Destination]`; repo/keys are only created there.

### 9.4 Errors with Action (FR-37)

Pattern (GUI, notification, history), HIG order: **What happened** (one sentence, glossary) · **Cause** with **origin** (restic, server, network — do not blame Kestic) · **Action** as a button. Raw message collapsible under "Details". Unknown exit code: "Unknown error (Exit n)" + raw message (P6). Never description only, never raw text only, never silent.

> "Backup 'Projects' failed: The S3 storage rejected the saved password." `[Update Saved Password…]` `[Details]`

### 9.5 Quit Kestic (NFR-11)

Only in the tray "Quit Kestic…" → `PromptDialog` "Quit Kestic?": "Scheduled backups will not run until Kestic is started again." `[Quit Kestic]` `[Cancel]`. If a run is active: additionally "The running backup '…' will be cancelled." No other path stops the daemon (not even a notification action).

### 9.6 Settings (U3)

![settings light](assets/kestic-settings-light.png)

Separate window "Configure Kestic", **one** `FormLayout` page with sections. Changes take effect immediately (HIG), except actions with consequences (download, switching the restic source): those only via button.

| Section | Content |
| --- | --- |
| Appearance | `Expert mode` (switch) with explanatory sentence stating what additionally appears (E16, K2) |
| Background Service | Status "running · starts with session"; permanent notice "Closing the window does not quit Kestic; backups keep running. Quit via the Kestic icon in the System Tray." (U9); `[Autostart in System Settings…]` |
| Schedules & Monitoring | Default "overdue after n missed slots". "Manual only: notice after n days" (default 7, global): a "manual only" backup whose last success is older shows "Not backed up for n days" on its card ([zustaende.md](zustaende.md) §6.2); it never becomes "overdue" and triggers no notification. Global pause is not here, but in the hamburger menu/tray, shown in the status bar. Under **Monitoring & Notifications**, "Recovery kit test reminder:" `ComboBox` (`Off` default, `Every 6 months`, `Every 12 months`; `#478`) gently reminds on Overview and the kit page without blocking backups or sending desktop notifications |
| Notifications | Switches under the label "Notify on:" per event kind (F3): "Errors", "Warnings", "Overdue backups", "Failed maintenance"; in default size two-column (label, switch) (restic updates only with FR-51 post-MVP); `[System Settings for Notifications…]` |
| restic | Rows in `FormLayout`: "Source:" the chosen source, for Automatic with the used one behind it ("Automatic (System)"); "Version:" the used version; if supported (from 0.18.0) but older than the tested current one, followed by "· recommended: 0.20.0", below 0.18.0 "too old, at least 0.18.0" (not "stale": that word is reserved for locks); "Program:" path of the used binary; "Available:" both versions when system and app-managed restic are present ("System 0.18.1 · Managed by Kestic 0.20.0"). Explanatory sentence "why 0.18.0" only when a version is too old; `[Change restic Source…]` (dialog with Automatic · System · Managed by Kestic · Custom path; switching/download only on `[Apply]`), `[Update Now]` only when app-managed restic is the used, valid source (otherwise there is nothing for Kestic to update) (FR-33, FR-51, P23) |

"About Kestic" in the hamburger menu and via the version line in the tray (§10.1; without an open GUI the daemon starts `kestic --show-about`): separate dialog window "About Kestic" like "Configure Kestic", not a column in the main window; contains `Kirigami.AboutPage` without its own header bar, including restic version, `[Close]` at the bottom. Esc closes it, after which the main window is active again and focus remains where it was (e.g. on `☰`). If already open, it is brought to front. Author with name only, no email address. Language, colors, font follow the system.

- **Name:** The short description under the title (with restic version) explains the name: German «Der Name verbindet KDE und restic.» (English: "The name combines KDE and restic."). Under "Copyright" only the legal notice appears: German «Kestic ist ein unabhängiges Projekt und steht in keiner offiziellen Verbindung zu KDE e.V. oder dem restic-Projekt.» (English: "Kestic is an independent project and is not affiliated with KDE e.V. or the restic project.").

- **Version:** Header "Kestic 0.1.0" with the application (GUI) version. Section "Version" with two rows "Application: 0.1.0 · a561018" and "Background service: 0.1.0 · a561018" (version and short Git hash of the build, as in the daemon's startup line). A clean hash is a link to `https://github.com/Swissbite/kestic/commit/<hash>` (screen-reader name "Source code a561018"); `-dirty` appears without link, `unknown` is omitted. If the background service is unreachable: "unavailable".
- **Different build:** If version or (when both hashes are known) commit of application and background service differ — e.g. because the daemon restarted via `exec` after a package update while the open window still runs the old version — an Information notice appears at the top: "The background service is running a different version. Close and reopen Kestic to load the new version." When the daemon is unreachable or has no hash (older daemon), only the version counts.
- **Links:** Homepage `https://swissbite.github.io/kestic/`; "Report a Problem" → `https://github.com/Swissbite/kestic/issues`.

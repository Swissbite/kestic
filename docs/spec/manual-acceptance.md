# Manual Acceptance

Checks that a human must perform on the reference system (TUXEDO OS with Plasma): all ACs marked "Test: manual" (including those combined with automated levels) and the manual exit criteria per milestone. The exact wording is in the respective AC; part of [verhalten/index.md](verhalten/index.md).

## Procedure and Test-Card Format

- **Never check off yourself:** Set open `- [ ]` entries to `[x]` only when the testing person explicitly confirms the observed behaviour.
- **Preparation and header data:** Before testing, ensure `just verify` is green, name the required artifact (`cargo build --bin kestic` or `just deb` with path), and record tag/commit SHA as well as system details (OS, Plasma/Qt, restic version).
- **Test-card format per AC** (single items or small logical groups; for multiple items as an interactive checkbox checklist):
  1. **AC ID & short goal** – which risk or behaviour is tested.
  2. **Prerequisites** – `.deb`, test repository, clean config, or system setting (never endanger real user data; revert temporary system changes at the end).
  3. **Exact steps** – copyable commands and exact Plasma click paths (incl. `kcmshell6 <module>`).
  4. **Expected result** – precisely what should happen and what must *not* happen.
  5. **Feedback & cleanup** – request concrete confirmation, terminal output, or screenshot, and remind to reset changed settings.
- **Triage:** Classify every found issue immediately as an **acceptance blocker** (fix before milestone completion) or **follow-up issue** (non-blocking / separate scope).

## M0 Spike

Source: [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M0-02-1** – when `scripts/bootstrap.sh` runs, then the following are present: Rust toolchain per `rust-toolchain.toml`, restic 0.18.0 and latest, `rest-server`, `rclone` ≥ 1.65 (official release, not Ubuntu package 1.60.1), `sshd`; every downloaded binary verified via SHA256, restic additionally via PGP, `rest-server` and `rclone` additionally via PGP if the spike report records a published signature
- [x] **AC-M0-02-6** – then the spike report states for `rest-server` and `rclone` either "signed (PGP)" or "SHA256 only", and `bootstrap.sh` verifies accordingly
- [x] **AC-M0-03-1** – then the CXX-Qt crates in `Cargo.toml` are at the same version, `Cargo.lock` resolves them identically, and ADR-0001 justifies the choice between 0.8.1 and 0.10.0
- [x] **AC-M0-05-1** – when installed on TUXEDO, then: `Depends` contains `qml6-module-org-kde-kirigami (>= 6.24)`, `qml6-module-org-kde-kirigamiaddons-datetime (>= 1.11)`, `qml6-module-org-kde-kirigamiaddons-tableview (>= 1.11)`; `Recommends` `restic (>= 0.18.0)`; `kestic.notifyrc` sits under `/usr/share/knotifications6/`; the app launches from the application menu; `/etc/xdg/autostart/<app-id>.daemon.desktop` with `Exec=kestic daemon --autostart` is present
- [x] **AC-M0-05-2** – when `apt remove` runs, then `/etc/xdg/autostart/<app-id>.daemon.desktop` still exists as a conffile, contains `TryExec=/usr/bin/kestic`, and on next login no Kestic process starts
- [x] **AC-M0-05-3** – when `apt purge` runs, then `/etc/xdg/autostart/<app-id>.daemon.desktop` is gone; a user override with `Hidden=true` in `~/.config/autostart` may remain (ineffective without the system entry)
- [x] **AC-M0-08-1** – then ADR-0001 names exactly one secret backend for automated tests (headless keyring in `dbus-run-session` or file backend behind the secret trait) with rationale
- [x] **AC-M0-10-1** – when PowerDevil's inactivity timeout expires, then the laptop does not go to sleep
- [x] **AC-M0-11-2** – when registering a progress view via `org.kde.JobViewServerV2.requestView` (zbus, from Rust) and reporting progress, then Plasma shows progress with "Cancel" in the notification area
- [x] **AC-M0-11-3** – when switching between light and dark color schemes, then the icon color adapts
- [x] **AC-M0-11-4** – when the user disables an event in System Settings, then no popup appears for it anymore; result (works / does not work) in the spike report
- [x] **AC-M0-11-5** – when changing the SNI status from `Active` to `Passive` and back, then the icon moves into the expanded area and back into the visible panel on `Active`
- [x] **AC-M0-11-6** – when triggered, then the right System Settings module opens in each case; module names in the spike report
- [x] **AC-M0-11-8** – when Ctrl+Shift+B is pressed, then it triggers "Back up now"; any conflict with a global Plasma shortcut is recorded or ruled out in the spike report

## M1 Walking Skeleton

Source: [verhalten/zeitsteuerung.md](verhalten/zeitsteuerung.md), [verhalten/oberflaeche.md](verhalten/oberflaeche.md), [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M1-09-5** – then `docs/spec/dbus-api.md` describes all methods and signals of v1, including `ManualRunBlocked`
- [x] **AC-M1-11-3** – when "Quit Kestic…", then first warning "Scheduled backups will only run again when Kestic is started.", daemon exits only after confirmation
- [x] **AC-M1-11-5** – when the tray is queried, then status `running` with progress
- [x] **AC-M1-13-3** – when operated with keyboard only (Tab, Enter, Esc), then all fields and buttons are reachable and activatable
- [x] **AC-M1-17-3** – when `.deb` is installed, session restarted, and one local and one REST backup are run manually, then both complete even with the main window closed
- [x] **AC-M1-17-4** – when `apt remove` and session restart, then `/etc/xdg/autostart/<app-id>.daemon.desktop` is still there with `TryExec=/usr/bin/kestic`, and no Kestic process starts
- [x] **AC-M1-17-5** – when `apt purge`, then the autostart entry under `/etc/xdg/autostart` is gone
- [x] **Exit criterion** – Manual acceptance: tray, notification, look & feel of main window (tab bar, status bar, lists, forms).

## M2 Backup Configuration

Source: [verhalten/backup.md](verhalten/backup.md)

- [x] **AC-M2-02-4** – when keyboard only (Tab, Enter, Space, Esc), then adding, editing, removing, saving a rule is possible; every control has an accessible name
- [x] **AC-M2-06-4** – when keyboard only, then fields, presets, preview, and confirmation are reachable
- [x] **AC-M2-11-3** – (manual) – comprehensibility of exclude and retention editors checked by a person without restic knowledge
- [x] **Exit criterion** – Manual acceptance: comprehensibility of exclude and retention editors.

## M3 Automation

Source: [verhalten/zeitsteuerung.md](verhalten/zeitsteuerung.md)

- [x] **AC-M3-08-4** – when a scheduled run is running, then tray shows status and progress, afterwards the run appears in history
- [x] **AC-M3-09-4** – (F9, manual) – close lid during a real run; after wake-up the backup continues or restarts; PowerDevil prevents automatic sleep on inactivity during a run
- [x] **AC-M3-12-2** – when cancelled there, then the run ends with `cancelled`
- [x] **AC-M3-14-6** – when keyboard only, then all fields are reachable, every control has an accessible name
- [x] **Progress during backup** – when a backup is running and restic is still looking through files, then card, backup detail, and progress view in the notification area show an indeterminate bar and no percentage; afterwards percentage without jumping backwards ([restic-integration.md](restic-integration.md) "Progress During Backup")
- [x] **Exit criterion** – A backup runs for one week on schedule on the laptop (parallel to M4/M5 possible), including AC/battery switching and suspend (manual acceptance). Shortened by the maintainer on 2026-11-22 to four days (Nov 19–22) and accepted: scheduled runs on time, catch-up after daemon downtime, "waiting: AC power" until plugged in, network switch via hotspot and suspend (see above), maintenance queued after backup, daemon restart after package updates.
- [x] **Exit criterion** – Manual acceptance: lid closed during run, PowerDevil/Portal inhibit, hotspot.

## M4 Restore

Source: [verhalten/wiederherstellen.md](verhalten/wiederherstellen.md)

Preparation for all items: install `.deb` (`just deb`, then `sudo apt install ./target/debian/kestic_*.deb`), restart Plasma session. Use a test backup to a test destination with at least two snapshots ("Back up now" twice with a change in between); never a production repository. Restore only into a new folder or a test folder, never over real data.

- [x] **AC-M4-01-4** – when using keyboard only, then all snapshots can be selected and compare, browse, restore can be triggered
  1. Open Kestic, Tab to tab bar, arrow keys to "Snapshots", Enter.
  2. Tab to "From which backup?", arrow keys to select the test backup, Enter: on the right its snapshots appear, newest first.
  3. Tab into the snapshot list, Up/Down to reach every snapshot once (focus frame visible). A single Tab leaves the list to the next control, Shift+Tab returns to the same snapshot (AC-M4-01-7).
  4. Right-click a snapshot, holding the button for one second: the menu opens on press at the pointer position; Esc closes it, even with the pointer over "Browse". Five times on different snapshots: the menu opens every time (AC-M4-01-8).
  5. On a snapshot, press Menu key (or Shift+F10), choose "Compare with previous", Enter: differences appear.
  6. Back in the snapshot list, Enter on a snapshot: the folder list opens (Browse).
  7. Shift+F10 on a snapshot, "Restore…", Enter: dialog opens with "Into new folder" preselected. Tab steps in order through "Into new folder" → "Choose…" → "To original location" → "Cancel" → "Restore now" → ✕ (close button in header) and back to the start without leaving the dialog; Shift+Tab in reverse. Esc closes it, focus returns to the list (AC-M4-05-27).
  8. Expected: every step without mouse, every control with visible focus. Feedback: "works" or the step where it gets stuck.
- [x] **AC-M4-03-3** – when using keyboard only, then folder list navigates into subfolders and breadcrumb returns to any parent level (no expandable tree view), and entries can be marked for restore
  1. Open a snapshot for browsing with Enter as above.
  2. Tab into the folder list, Up/Down to pick a folder, Enter: it opens, breadcrumb grows by one segment. Go two levels deep, pick an entry, Space: checkbox is checked, bottom shows "1 item selected", "Restore selection…" is active. In a folder with many entries, a single Tab leaves the list (AC-M4-01-7).
  3. Tab or Shift+Tab to a parent segment of the breadcrumb, Enter: that level opens, selection stays. All the way to the top level. There is no expandable tree.
  4. "Clear selection", back to the top level of the snapshot, Ctrl+A (or click the checkbox in the table header left of "Name"): all entries are selected, the header checkbox shows "all", the action is called "Restore all…". It opens the "Restore snapshot" dialog like "Restore…" in the context menu; Cancel. Inside a subfolder, Ctrl+A: the action is called "Restore selection…" (AC-M4-03-8, AC-M4-05-26).
  5. Breeze Light and Dark (System Settings → Colors & Themes → Global Theme): breadcrumb segments drawn once, hover and pressed states clearly readable.
  6. Feedback: "works" or step and screenshot.
- [x] **Rendering under Breeze** – when the main window on the Plasma desktop is resized narrow (below about 600 px), then no other page bleeds through and no white box covers the bottom tab bar; progress bars (card of a running backup) and spinboxes (e.g. retention, schedule) look as before M4, digits not clipped
  1. Open Kestic, resize window narrow, go through all tabs including "Snapshots".
  2. Resize window wide again; start a backup and inspect the card with progress bar.
  3. Edit backup → Retention and Schedule: inspect spinboxes with two-digit values.
  4. Slowly resize the window from wide to narrow: tab bar and columns switch at the same width; never bottom tab bar with two columns. Just above that width, browse a snapshot: short names (e.g. "david") appear untruncated in the folder list (AC-M4-01-9).
  5. Feedback: "looks like before" or screenshot of deviation.
- [x] **Exit criterion** – Manual acceptance: restore from a real network destination (e.g. NAS).
  1. Set up a REST destination on the NAS with a dedicated test repository (never the production repository), back up a small test backup (e.g. a folder `~/kestic-restore-test` with a few files and a subfolder) twice, modifying a file in between.
  2. New folder: pick a file and a folder from the newer snapshot, "Restore selection…", keep "Into new folder", "Restore now". Expected: everything under `~/Restored/<Backup> <Date> <Time>`, run in "History" with kind "Restore" and no error or warning, the restic command under "Commands" contains `--overwrite never`.
  3. Original location: modify a file in `~/kestic-restore-test`, pick it from the older snapshot, "To original location", "Existing files: Never overwrite": preview lists the file as "not overwritten"; "Restore now", file remains unchanged.
  4. Same with "Always": preview warns "1 file will be overwritten. This cannot be undone."; only "Overwrite and restore" writes, afterwards the file has the content from the snapshot.
  5. During a restore (a larger selection so it runs long enough), click "Back up now" on the same destination: both run concurrently. The in-window notice shows the restore icon (no white box, including under Breeze Dark) and a speed; the Plasma job shows a speed above 0 (AC-M4-05-29, AC-M4-05-30).
  6. Start another restore and click "Cancel" in the notice: it shows neutral "Restore cancelled" with the stop icon, not red. Close the notice with ✕ and start another restore: the notice "restoring" with "Cancel" appears again (AC-M4-05-29).
  7. In the restore dialog "Choose…" and in the file dialog, select a network folder (e.g. `smb://…` under "Network"): target remains, dialog says "Network folders like smb:// cannot be chosen directly. Mount the folder first or choose a local folder." (AC-M4-05-28).
  8. Afterwards delete `~/kestic-restore-test`, `~/Restored`, and the test repository on the NAS manually.
  9. Feedback: "works" per step or the step where it gets stuck.

## M5 Destinations and restic Provisioning

Source: [verhalten/ziele.md](verhalten/ziele.md)

Preparation for all items: install `.deb` (`just deb`, then `sudo apt install ./target/debian/kestic_*.deb`), restart Plasma session. Use only test destinations and test repositories, never a production repository. The exit criterion "Local, REST, SFTP, S3 destinations tested; others via generic form" is covered by the integration tests in `just verify`.

- [x] **Exit criterion** – On TUXEDO without system restic: Kestic downloads restic verified and backs up.
  1. Remove system restic for the test: `sudo apt remove restic` (afterwards `which restic` produces no output). Move an existing `~/.local/share/kestic/restic` aside beforehand: `mv ~/.local/share/kestic/restic ~/kestic-restic-backup` (if present).
  2. Open Kestic. Expected: message "restic not found; at least 0.18.0 required" with "Download restic"; before the click, Kestic makes no network requests.
  3. Click "Download restic". Expected: in "Configure Kestic" → "restic", the steps appear (download, verify, install) with progress bar and "Cancel"; afterwards "Source: Automatic (Managed by Kestic)", version of the latest restic release, and "Program: ~/.local/share/kestic/restic".
  4. In terminal: `~/.local/share/kestic/restic version` reports the same version; `ls -l ~/.local/share/kestic/` shows `restic` with `-rwxr-xr-x` and no `.restic-download-*` file.
  5. Create a test backup (e.g. a folder `~/kestic-m5-test` with a few files) to a local test destination and click "Back up now". Expected: run finishes without error; under "History" → run → "Commands", `/home/<user>/.local/share/kestic/restic` is listed as program.
  6. Cleanup: `sudo apt install restic`, optionally move `mv ~/kestic-restic-backup ~/.local/share/kestic/restic` back; delete test backup, test destination, and `~/kestic-m5-test`. In "Configure Kestic" → "restic", "Available:" then shows both versions.
  7. Feedback: "works" per step or the step where it gets stuck, with screenshot.
- [x] **Exit criterion** – Manual acceptance: real network destination (e.g. NAS) (REST or SFTP).
  1. Create an empty test directory on the NAS reachable via SSH (e.g. `/volume1/kestic-m5-test`), and verify `ssh <user>@<NAS>` logs in with the SSH key without a password.
  2. "Add destination" → "NAS / server via SSH": enter host, port, user, and path, "Test connection". Expected: if Kestic does not know the server yet (neither in `~/.ssh/known_hosts` nor in `~/.local/share/kestic/known_hosts`), "Trust this server?" appears with server, key type, and fingerprint. Compare the fingerprint with the one on the NAS (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the NAS), "Trust server". Then "Reachable".
  3. "Next", choose a repository password, create. Create a test backup (`~/kestic-m5-test`) to this destination and click "Back up now". Expected: run finishes without error; `~/.ssh/known_hosts` is unchanged (compare `ls -l --time-style=full-iso ~/.ssh/known_hosts` before and after the test).
  4. Briefly stop the SSH service on the NAS or unplug the laptop's network cable and click "Back up now". Expected: within 15 seconds "Destination unreachable", no run with restic error text. Then restart the service or plug the cable back in.
  5. Edit destination: replace host with the NAS's IP address, "Test connection". Expected: again "Trust this server?" (different name), after trusting "Reachable", save without further prompt; the next "Back up now" finds its previous snapshot (in the "Snapshots" tab both snapshots appear under the same backup).
  6. Rendering under Breeze Light and Dark: in the "Destination type" step and in the drive list (plug in USB stick, "External drive / USB"), the title of every row is not smaller than the line below it, and the icon of the selected row remains visible.
  7. Cleanup: remove test backup and destination in Kestic ("Remove from Kestic…"), manually delete the test directory on the NAS and `~/kestic-m5-test`.
  8. Feedback: "works" per step or the step where it gets stuck, with screenshot.

## M6 Onboarding and Security

Source: [verhalten/schluessel.md](verhalten/schluessel.md), [verhalten/oberflaeche.md](verhalten/oberflaeche.md), [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M6-01-7** – when setting up the first backup "Home → external disk", then it succeeds without help in at most 5 steps. Verified on `m6.127` (after #460, #464, #465): Home → external drive in ≤ 5 steps.
- [x] **AC-M6-08-1** – when reading the "Threat Model" section, then it lists as accepted that processes of the same user read secrets (Secret Service, `kestic secret get`, `/proc/<pid>/environ`), and as risks with countermeasure kit file (F8) and export script without secrets (F16). Threat model read and confirmed by maintainer.
- [x] **AC-M6-08-2** – when reading the "Threat Model" section, then it describes attacker model, boundaries (root, physical access), and an assessment per risk. Threat model read and confirmed by maintainer.
- [x] **AC-M6-09-2** – when the test traverses the focus chain via simulated Tab, then it reaches every activatable element exactly once in visible order, and Enter or Space activates it. Accepted live on TUXEDO OS 24.04 / Plasma 6.6.
- [x] **AC-M6-09-3** – when the test reads `Accessible.name` for every activatable element, then it is non-empty, and status information is present as text or icon in addition to color. Accepted live on TUXEDO OS 24.04 / Plasma 6.6.
- [x] **AC-M6-09-6** – when reading `ACCESSIBILITY.md`, then it claims nothing as verified that neither an AC nor manual acceptance substantiates. Checked and confirmed by maintainer.
- [x] **AC-M6-09-7** – when every MVP screen is inspected manually in Breeze High Contrast and with an RTL locale, then every label remains readable and unclipped, and status information is recognizable without color as well. Accepted live on TUXEDO OS 24.04 / Plasma 6.6 (Breeze High Contrast and `LANGUAGE=ar`).
- [x] **AC-M6-23-5** – when the `.deb` is opened in Discover on TUXEDO OS, then name "Kestic", developer, license, icon, and screenshots are shown. Verified on TUXEDO OS 24.04 / Plasma 6.6: `net.daester.Kestic.metainfo.xml` is in the `.deb` and passes `appstreamcli validate`; for individual local `.deb` files Discover shows metadata from `DEBIAN/control` (rich AppStream/screenshot rendering in Discover requires DEP-11 repository metadata, post-MVP in #276).
- [x] **AC-M6-24-1** – when the UX review is performed, then there is a report per review perspective with findings (screen or flow, problem, HIG reference, suggestion, group). UX review reports completed for all perspectives.
- [x] **AC-M6-36-13** – when the user logs out and back in on the reference system during a running backup to an SFTP or REST destination, then the run appears as `interrupted` in history, no lock of this machine remains on the destination, and the backup starts again afterwards. Verified live on `m6` (`928806b9`, after #482 and #485): Plasma logout during active SFTP backup cleans up cleanly (Exit 130, no stale locks on the NAS), history shows "Interrupted because Kestic was quit", subsequent runs complete cleanly.
- [x] **AC-M6-41-11** – when the five flows from AC-M6-24-1 (b) and the tray menu are operated with Orca on the desktop, then Orca reads names, status, and errors as in AC-M6-41-1 to -10, and the tray entry's title contains the overall status. Orca walkthrough of the five core flows and the System Tray status title accepted live on Plasma 6.6.
- [x] **Exit criterion** – new machine with recovery kit, real destination (a second machine or fresh user sets up Kestic with the recovery kit against a real destination, takes over the backups, and restores a file). Accepted live against a real Synology SFTP destination: reconnected with recovery kit, took over backups, and cleanly restored 621,041 files.

## M7 Updates, Help, and Care

Source: [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M6-13-6** – *Given* a person without restic knowledge, *when* they set up a backup and restore a file using the handbook alone, *then* (a) they find the answers without further help. Accepted live on `v0.7.0-m7.37` (`9620ebdd`) on TUXEDO OS 24.04 / Plasma 6.6 (TUXEDO Dark): `F1` / `☰ → Handbook` opens the bundled offline handbook, navigation/scrollspy/theme/relative links and contextual error help links (`troubleshooting/index.html#destination_unreachable`) work; additionally live spot checks passed for upgrade APT source (`kestic.sources`), unified snapshot list incl. delete, TUXEDO Dark contrast, hourly schedule, password change, recovery kit on removable media, diagnostic export (`0600`, `StrictHostKeyChecking` intact), "Show command", and restore.
- [x] **AC-M7-276-7** – *Given* a real full release with signed APT repository on GitHub Pages `/apt/` on TUXEDO OS / Plasma, *when* the `.deb` is installed, the APT source configured, and KDE Discover or `apt update` run, *then* (a) Discover shows name "Kestic", developer, license `GPL-3.0-or-later`, icon, screenshots, and release notes, and (b) `apt upgrade` / Discover automatically detects follow-up releases *(check after release of `v0.7.0`, part (b) with the first follow-up release)*.
  - [x] **Part (a):** Verified live on `v0.7.0` on TUXEDO OS / Plasma (upgrade `0.7.0~m7.37-1 → 0.7.0-1`): `apt update` / `apt policy kestic` without signature warning, Discover shows name, developer, license `GPL-3.0-or-later`, icon, screenshots, and release notes.
  - [x] **Part (b):** Verified live on 2026-12-14 (`apt upgrade` from `0.7.1-1` to `0.7.1~next.15+3.g0dacbc0-1` via `/apt/` succeeded).
  1. After full release `v0.7.0`, run `sudo apt update` and `apt policy kestic` in the terminal; verify no signature warning appears and `https://swissbite.github.io/kestic/apt` is listed.
  2. Open KDE Discover and view "Kestic"; verify name, developer, license `GPL-3.0-or-later`, icon, screenshots, and release notes are displayed.
  3. On the next full release (e.g. `v0.7.1`), verify `apt upgrade` or Discover offers the update automatically.

## M8 – Mount snapshot/destination read-only (`restic mount` / FUSE, #552)

Source: [verhalten/wiederherstellen.md](verhalten/wiederherstellen.md)

- [x] **AC-M8-552-real** – *Given* a TUXEDO OS / Plasma system with `fuse3`, *when* a snapshot is mounted via "Mount as folder…", *then* (a) `restic mount` mounts the destination under `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>` (`0700`), (b) "Open folder" opens Dolphin directly in the snapshot folder (read-only), and (c) "Unmount", "Quit Kestic…", or logging out of the Plasma session cleans up the mount without leftover locks. Accepted live on TUXEDO OS / Plasma 6.6 with `fuse3` (2026-12-15/16) by the maintainer: read-only `restic mount` under `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>` (`0700`), Dolphin opens `snapshots/` and snapshot folder, clean unmount, EBUSY confirmation dialog for forced unmount (#625), and highlighted "Open in folder" button (#627).

## M9 – USB automation, excludes & reliability (v0.10.0)

Source: [verhalten/zeitsteuerung.md](verhalten/zeitsteuerung.md), [verhalten/schluessel.md](verhalten/schluessel.md), [verhalten/backup.md](verhalten/backup.md)

Preparation for all items: install `.deb` (`just deb`, then `sudo apt install ./target/debian/kestic_*.deb`), restart Plasma session. Use only dedicated test folders and a dedicated test USB stick / USB HDD (never real user data or a production repository).

- [ ] **AC-M9-706-real / AC-M9-707-real / AC-M9-708-real** – *Given* a real USB stick or USB HDD on TUXEDO OS / Plasma, *when* configured with **When drive is connected**, unplugged, plugged back in (including across a mountpoint shift and a different USB stick with a UUID mismatch), and ejected via **Safely Remove**, *then* (a) disconnected state is calm (**Drive not plugged in**, neutral color, **Safely Remove** hidden), (b) plugging in triggers the backup automatically once mounted and holds a read-only directory handle during the run so premature unmount is prevented, (c) clean completion emits the transient notification with **Safely Remove**, (d) clicking **Safely Remove** (in the notification, Overview, Backup Detail, or Destination Detail) unmounts, locks LUKS if encrypted, powers off/ejects via UDisks2, and switches immediately to **Drive not plugged in**, (e) re-plugging within the minimum interval does not re-run, (f) mounting at a different mountpoint path with the same filesystem UUID still resolves and backs up, and (g) plugging in a different drive at the same mountpoint with a different UUID reports UUID mismatch and refuses to back up.
  - [x] **Parts (a)–(f):** Verified live on `v0.9.3-next.20` (`f7cb2c1d`, TUXEDO OS / Plasma, 2026-12-25): **When drive is connected** (`1 h` / `1 day`), calm **Drive not plugged in** without overdue and **Safely Remove** hidden, auto-trigger on connect, cooldown suppresses duplicate run, mountpoint shift resolves by UUID and backs up, `udisksctl unmount` refused while running, transient completion notice with **Safely Remove**, and **Safely Remove** unmounts/locks/ejects cleanly.
  - [ ] **Part (g) (UUID mismatch live):** Left open (not executed live during `v0.10.0` acceptance; covered by automated integration tests `ac_m9_706_3_*`).
  1. Prepare a dedicated test USB stick or USB HDD (e.g. a single ext4 partition, optionally LUKS-encrypted) and a small test source folder `~/kestic-usb-test`.
  2. In Kestic, add the USB drive via **Add Destination** → **External Drive / USB**, create a backup of `~/kestic-usb-test` to it, and run **Back Up Now** once to verify the initial backup.
  3. Open **Backup → Schedule**, set frequency to **When drive is connected**, set minimum interval to `1` hour, under **Unplugged drive:** enable **Use custom reminder threshold** and set **Days before unplugged reminder** to `1`, and save.
  4. Unplug the USB drive (after unmounting it first). Expected: Overview and Destination Detail show **Drive not plugged in** with neutral text color (not red/overdue) and **Safely Remove** is hidden.
  5. Plug the USB drive back in (unlocking LUKS in Plasma if encrypted). Expected: Kestic detects the mount and starts the backup automatically; Plasma notification area / System Tray show progress. While the backup is running, verify `udisksctl unmount -b <partition>` refuses with busy because Kestic holds the directory handle.
  6. Wait for the backup to finish. Expected: a transient Plasma notification reports completion and offers **Safely Remove**.
  7. Click **Safely Remove** (either in the notification or on Overview / Backup Detail / Destination Detail). Expected: the drive unmounts (and locks LUKS if encrypted), powers off/ejects cleanly, and Kestic immediately shows **Drive not plugged in**.
  8. Plug the USB drive in again within the 1-hour minimum interval. Expected: no automatic backup starts.
  9. **Mountpoint shift & UUID mismatch:** Mount the test USB drive at a different mountpoint (e.g. rename its filesystem label or mount manually under `/run/media/$USER/kestic-shift-test`) and trigger **Back Up Now** — expected: Kestic updates the resolved path by UUID and backs up cleanly. Then unmount it and mount a *second* test USB stick (different UUID) at the original mountpoint path — expected: Kestic detects the UUID mismatch and refuses to back up.
  10. Cleanup: eject and unplug the test USB drive(s), remove the test backup and destination in Kestic (**Remove from Kestic…**), and delete `~/kestic-usb-test`.
  11. Feedback: "works" per step or the step where it gets stuck, with screenshot if applicable.

- [x] **AC-M9-478-real** (optional spot-check) – *Given* a destination with an active recovery kit, *when* **Test Recovery Kit…** is run from Destination → **Recovery Kit**, *then* (a) a wrong passphrase reports a calm mismatch without locking or modifying the repository, (b) the matching recovery passphrase reports success and updates the "Last tested on <date>" label immediately, and (c) enabling **Every 6 months** under **Configure Kestic…** persists across reopen. Verified live on `v0.9.3-next.20` (`f7cb2c1d`, TUXEDO OS / Plasma, 2026-12-25): wrong/everyday password reported a calm mismatch (`OtherKey`), matching recovery passphrase succeeded and updated "Last tested on" immediately, and the 6-month reminder persisted across reopen and reset cleanly to Off.
  1. Open a test destination → **Recovery Kit** → **Test Recovery Kit…**, enter a wrong passphrase, and confirm. Expected: calm mismatch message; repository remains untouched.
  2. Run **Test Recovery Kit…** again with the matching recovery passphrase. Expected: success message and "Last tested on <date>" updates immediately.
  3. Open **Configure Kestic…** → **Monitoring & Notifications**, set recovery kit test reminder to **Every 6 months**, close and reopen **Configure Kestic…** to confirm persistence, then reset to **Off**.
  4. Feedback: "works" or any issue observed.

- [x] **AC-M6-65-real** (#140, optional spot-check) – *Given* an active backup to a local or SFTP test destination, *when* the background service is terminated unexpectedly (`kill -9 $(pgrep -f '^(/usr/bin/)?kestic daemon')`), *then* the active `restic` child receives `SIGTERM` via `PR_SET_PDEATHSIG`, exits promptly, and leaves no stale lock in the repository (or if Go's `SIGPIPE` wins the race on `SIGKILL`, Kestic detects and unlocks the stale local lock cleanly). Verified live on `v0.9.3-next.20` (`f7cb2c1d`, TUXEDO OS / Plasma, 2026-12-25): `kill -9` during an active backup left `pgrep -a restic` empty immediately, left no stale repository lock, marked the run Interrupted, and the subsequent backup ran cleanly.
  1. Start a manual backup of a test folder large enough to run for a few seconds, then run `kill -9 $(pgrep -f '^(/usr/bin/)?kestic daemon')` in a terminal.
  2. Wait 2 seconds, then check `pgrep -a restic` (no lingering `restic` child) and reopen Kestic (or run `restic locks` via **Copy Shell Environment**). Expected: the run is recorded as interrupted, and either no stale repository lock remains or Kestic detects the stale local lock and unlocks it cleanly.
  3. Feedback: "works" or any issue observed.

# Post-MVP

Part of [verhalten/index.md](../verhalten/index.md).

Not yet split into milestones. Sorted by the guiding principle (decision 2026-12-02): "GUI" for UI features, "Shell path" for pro options via the documented shell environment instead of exotic GUI options, and "Dropped" for superseded or cancelled items. Ordering within groups is open.

## GUI

| ID / Tag | Origin | Requirement |
| --- | --- | --- |
| FR-14 | P2 | `restic copy` between destinations; also take over a relocated repo with a new repo ID (match snapshots via `original`, confirmation, new kit; formerly M5-S09). Detect relocated repos when editing a connection (match known snapshots, notice "Relocated repository detected", state "Kit missing" after relocation, field "Password of the new repository"): in the MVP, Kestic only compares the repo ID (FR-56) |
| FR-22 | P2 | Trigger "external disk plugged in" — **delivered in [Milestone 15](https://github.com/Swissbite/kestic/milestone/15)** (`#706`, `#707`, `#708`: `When drive is connected` schedule, calm offline USB status & unplugged reminder, ejection protection, finished notification, and `Safely Remove`) |
| FR-23 | P2 | Import existing configuration |
| FR-27 | P2 | Linter for exclude rules — **partially delivered in [Milestone 15](https://github.com/Swissbite/kestic/milestone/15)** (`#709`: ineffective `!` negations, missing `$` before `HOME/…`, and duplicate/redundant rules with one-click fixes; additional linter checks remain open) |
| FR-32 | P2 | Copy exclude rules / templates |
| FR-35 | M6-Kickoff | **Print** kit: `v0.6.0` displays the kit and exports it as a file |
| FR-38 | M6-Kickoff | "Communicate expectations for the first backup": duration and resuming after interruption (size estimation has AC-M6-01-5) |
| FR-44 | P2 | Assign unassigned snapshots to a backup |
| FR-51 | P2 | Weekly check for new restic releases with System Tray notice (formerly M5-S08); in the MVP, `[Update now]` (`[Jetzt aktualisieren]`) updates |
| FR-54 | P2 | Progress in the taskbar |
| FR-55 | P2 | No system notification when window is active |
| – | P2 | SFTP with an SSH key that has a passphrase, without ssh-agent: passphrase in the password store (in the MVP only passphrase-less keys or ssh-agent, [architecture.md](../architecture.md) "Secrets") |
| – | P2 | "Configure Shortcuts…" («Tastenkürzel einrichten…») in the main menu: editor for all shortcuts ([ui/stil-und-texte.md](../ui/stil-und-texte.md) §13.1) |
| – | P2 | Restore directly into a network folder (`smb://`, etc.) from the system file dialog; not via kio-fuse, which buffers every file locally first (double space) and fails poorly on network errors (decision on #154) |
| FR-09 | Luxury | Auto-exclude presets with exceptions |
| FR-26 | Luxury | Size explorer |
| – | Luxury | "Previous Versions…" in Dolphin's context menu: shows versions of a file across all snapshots (identical versions grouped) and offers "Save this version as…" via `restic dump`; never overwrites silently |
| FR-48 | P3 | Danger Zone – delete backup completely |
| B13 (iii) | UX-Review (#107) | Append-only / immutable destinations (#387): a toggle that skips `forget` and `prune` (in M6, a known limitation in README, AC-M6-13-9) |
| B15 | UX-Review (#107) | Reason for missed schedule slots (machine off, sleep, destination unreachable, run conditions) on the card and in the "overdue" notification ("4 schedule slots missed – machine was off"); requires recording per slot in the scheduler (in M6 only "Last successful", S42) |
| B19 | UX-Review (#107) | "Deleted files" filter in the "Restore" area: compares the latest snapshot against disk and lists what is missing there |
| M6-S48 (#266) | Deferred from M6 | Lock from another machine: show holder, remove stale foreign lock |
| M6-S66 (#207) | Deferred from M6 | CA and client certificate fields for HTTP destinations (until then: system certificate store and a message stating what to do, AC-M6-11-4; the guide is a help entry, AC-M6-13-5) |

## Shell Path

| ID / Tag | Origin | Requirement |
| --- | --- | --- |
| FR-16 | P2 | Apply exclude rules retroactively (`rewrite --forget`) |
| FR-20 | P2 | Pre/post hooks |
| FR-40 | P2 | `check --read-data-subset` |
| FR-41 | P2 | General key management (list keys, add/remove arbitrary keys; "Change Repository Password…" / «Repo-Passwort ändern…» is in the GUI, FR-41a) |
| FR-43 | P2 | Bandwidth limits |
| FR-47 | P2 | Expert options for `prune` |
| B13 (ii) | UX-Review (#107) | "Check with restic" in "Test path": `backup --dry-run -vv` on that exact path, so marker files and size rules are also checked (in M6, "Test path" only states what it does not check, AC-M6-47-3) |
| B13 (iv) | UX-Review (#107) | `--iexclude` per rule (case-insensitive); multiple marker files per backup |

## Dropped

| ID / Tag | Origin | Requirement |
| --- | --- | --- |
| M6-S07 (#233) | Deferred from M6 | Export as shell script (FR-24); in the MVP, the shell environment (M6-S60, #380) covers the shell path |
| FR-46 | P2 | Keep snapshot permanently: dropped, because Kestic maintains no custom tag conventions beyond `kestic:<id>` and `kestic-meta:<id>`, as restic offers no native protection against deletion |

## Infrastructure & Quality

| ID / Tag | Origin | Contents |
| --- | --- | --- |
| FR-52 | P3 | Daemon as a separate binary without Qt |
| – | P2 | Flatpak ([architecture.md](../architecture.md) "Packaging", "Secrets") |
| – (F2) | M6-Kickoff | Add AC for "other errors": disk full and unknown exit codes do not permanently block the due schedule slot (built and tested, traceability) |
| – (P5) | M6-Kickoff | Add AC for progress rules (built and tested, traceability) |

---

## Deferred Story ACs (unchanged from M6)

**Halt before `restic unlock` (M6-S48):** Removing a foreign lock is a write path. Before implementation, the agent submits the design as a halt issue (like #242): which lock counts as stale, the confirmation text, the exact command. Implementation starts only after the maintainer's reply; S48 is a maintainer-reviewed story.

### M6-S07 Export as Shell Script
- **AC-M6-07-1** (FR-24, F16) – *Given* `b1` with exclude rules, *when* exported, *then* (a) the script contains the rules inline (heredoc), (b) it contains the repo address, and (c) it contains `backup` and `forget` with tag `kestic:b1`, `--group-by tags`, and the full retention policy (all set `--keep-*` rules, P30) · Test: Unit (snapshot test)
- **AC-M6-07-2** (FR-24, F16) – *Given* the script, *when* searched for secrets and `kestic secret get`, *then* (a) neither is found, and (b) secrets are prompted via `read -s` · Test: Unit
- **AC-M6-07-3** (FR-24) – *Given* a `PATH` without `kestic`, *when* the script runs against a temp repo with password on stdin, *then* (a) a snapshot with `kestic:b1` is created, and (b) the exclude rules take effect · Test: Integration
- **AC-M6-07-4** (FR-24) – *Given* the script, *when* `bash -n` runs on it, *then* (a) exit 0 · Test: Unit
- **AC-M6-07-5** (FR-24) – *Given* a backup, *when* the backup's menu is opened, *then* (a) it contains "Export Configuration as Script…" («Konfiguration als Script exportieren…»), and (b) the entry opens a save dialog with a filename suggestion derived from the backup name · Test: GUI-Smoke
- **AC-M6-07-6** (FR-24) – *Given* a chosen path, *when* saved, *then* (a) the file has mode 0700 (owner-only, executable), (b) it starts with `#!/usr/bin/env bash`, and (c) Kestic prompts before overwriting an existing file and writes nothing on decline · Test: Unit (file permissions) + GUI-Smoke

### M6-S48 Lock from Another Machine (#107, B14)
Halt before implementation (section "Halt before `restic unlock` (M6-S48)" above in this chapter); maintainer-reviewed story. The ACs reflect the recommendation from the review; the reply to the halt issue confirms or modifies them before code is written. Spec: changes FR-19 in [requirements.md](../requirements.md) and P16 ("stale" today only covers locks of the own host whose process is no longer running; newly added is a stale lock of another host), [ui/zustaende.md](../ui/zustaende.md) §6.4, [ui/nebenseiten.md](../ui/nebenseiten.md) §8.5, and [ui/hauptbereiche.md](../ui/hauptbereiche.md) §7.7 (holder in detail).
- **AC-M6-48-1** (FR-19, #107, B14) – *Given* a lock in the repository, *when* the daemon checks the destination, *then* (a) it reports the holder: host, user, PID, created, last refreshed (from `restic list locks` and `restic cat lock`), and (b) the destination detail view shows these details · Test: Integration (lock of another host as fixture) + GUI-Smoke
- **AC-M6-48-2** (FR-19, NFR-08, #107, B14) – *Given* a lock of another host that counts as stale (recommendation, to be confirmed at halt: as in restic, not refreshed for more than 30 minutes), *when* "Release Lock…" («Sperre aufheben…») is chosen and confirmed, *then* (a) the `PromptDialog` names the host and age of the lock, (b) Kestic invokes `restic unlock` without `--remove-all`, and (c) cancelling changes nothing · Test: Integration (invocation log) + GUI-Smoke
- **AC-M6-48-3** (FR-19, NFR-08, #107, B14) – *Given* a lock of another host that is not stale, *when* the destination detail view is shown, *then* (a) "Release Lock…" («Sperre aufheben…») is disabled with a visible reason, and (b) no Kestic invocation contains `--remove-all` · Test: GUI-Smoke + Unit (search test)
- **AC-M6-48-4** (FR-19, #107, B14) – *Given* the texts, *when* searched, *then* (a) the action is called "Release Lock…" / «Sperre aufheben…» everywhere · Test: Unit (search test over `msgid`/`msgstr`)

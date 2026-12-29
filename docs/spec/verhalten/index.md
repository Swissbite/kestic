# Behaviour Specification

All active acceptance criteria (AC) since the MVP (`v0.6.0`, 38 MVP requirements from [requirements.md](../requirements.md), continuously updated from `v0.7.0` onwards) are organised by functional area in this directory. From M7 onwards, milestones and stories are planned directly on GitHub (Milestones and Issues); no new `docs/spec/milestones/m<n>-….md` files are created.

## Functional Areas

| Functional area | Contents | File |
| --- | --- | --- |
| Backup & History | Domain model, config TOML, sources, exclude rules, retention, backup run, history, logs, command transparency, shell environment | [backup.md](backup.md) |
| Restore | Snapshot list, compare, browse, search, restore, path mapping, mount-point warning, foreign snapshots | [wiederherstellen.md](wiederherstellen.md) |
| Destinations & restic | Destination types (Local, USB, REST, SFTP, S3, generic), host keys, availability, repo ID matching, restic runner and provisioning, error mapping | [ziele.md](ziele.md) |
| Onboarding & Keys | Onboarding, password check, secrets, recovery kit, key write path, metadata snapshot, take over backups, new machine, threat model | [schluessel.md](schluessel.md) |
| Scheduling & Daemon | D-Bus API, autostart, schedule, overdue, run conditions, backoff, queue, maintenance, locks, pause, monitoring, sleep, catch-up, package update, Plasma progress | [zeitsteuerung.md](zeitsteuerung.md) |
| UI & Accessibility | Main window, Overview, page actions, presentation, texts, System Tray, notifications, i18n, shortcuts, System Settings, screen reader, focus | [oberflaeche.md](oberflaeche.md) |
| Platform & Quality | Spike foundations (M0), `.deb` package, APT repository, AppStream, CLI, help, release artefacts, CI, spec checks, daemon shutdown (`SIGTERM`), revisions/conflicts, hygiene, code structure | [plattform-und-qualitaet.md](plattform-und-qualitaet.md) |

## Milestones and Releases

The MVP was built across seven completed milestones manually accepted on TUXEDO OS (M0 Spike → M1 Walking Skeleton → M2 Backup Configuration → M3 Automation, in parallel M4 Restore `v0.4.0` and M5 Destinations/restic `v0.5.0`/`v0.5.1` → M6 Onboarding and Security as MVP `v0.6.0`). Post-MVP topics are listed in [milestones/nach-mvp.md](../milestones/nach-mvp.md); new or changed ACs are added to the matching functional area above when a story finishes.

Versions and releases (`v0.4.0` to `v0.7.0`, thematic releases from `v0.7.1`, pre-releases on `next-release`) are described in [architecture.md](../architecture.md#release).

## Definition of Done and AC Format

- **Story:** All ACs of the story pass as automated tests in `just verify` ([test-strategy.md](../test-strategy.md)) and are recorded in the matching functional area; ACs marked "Test: manual" are tracked as open `- [ ]` test cards in the milestone's Closing issue ([test-strategy.md](../test-strategy.md) §Manual Acceptance) until accepted by the maintainer.
- **Milestone:** All stories of the GitHub milestone are complete, all open manual acceptance `- [ ]` test cards in the milestone's Closing issue ([test-strategy.md](../test-strategy.md) §Manual Acceptance) are checked off by the maintainer, and the closing PR to `main` adds the highlights in `docs/releases/<tag>.md`.
- **AC format:** `AC-M<n>-<story>-<nr>` (references in parentheses) – *Given* … *when* … *then* … · Test: Unit | Integration | D-Bus | GUI-Smoke | manual.

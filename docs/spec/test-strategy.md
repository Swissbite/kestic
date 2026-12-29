# Test Strategy

Every acceptance criterion (AC) in [verhalten/](verhalten/) is backed by an automated test, unless marked as "Test: manual" (tracked as open test cards in the milestone's Closing issue; see §Manual Acceptance below). Traceability: FR/NFR → Story → AC → Test; test names or comments name the AC ID.

## Verification Command

`just verify` = `cargo fmt --check` + `cargo clippy -D warnings` + `cargo nextest` + `cargo deny check` (licenses + advisories, Q1) + integration tests against the latest restic version, version-dependent ones additionally against 0.18.0 (`scripts/bootstrap.sh` downloads both, Q2; section "restic Versions") + QML smoke + offscreen screenshots per screen as artifacts for human acceptance (Q3) + `reuse lint` + size check per [architecture.md](architecture.md) §Code Structure. In CI, `heavy-integration` and `gui-smoke` each run in 4 parallel shards (`checks`, `clippy`, `build`, `release`, `unit`, `deb-check`, `site`, `spec-tests`). Green = story done.

## AC Structure and Test Quality

- **Numbered sub-statements:** Every statement after "then" in acceptance criteria is individually numbered `(a)`, `(b)`, `(c)`, ...; each sub-statement has its own assertion in the corresponding test.
- **Test scope:** One test function per AC or per story; no catch-all tests spanning multiple stories.
- **Strict assertions:** No assertion with `||` as a fallback and no `let _ =` on measured values or check results.
- **Effectiveness check:** Every test must fail if the tested feature is removed.

## Test Levels

| Level | Content | Tools |
| --- | --- | --- |
| Unit | pure logic in `core` (model, config, parser, scheduler with injectable clock P36, rules) | `cargo test` |
| Integration | against real restic and temp repo; REST via `rest-server`, S3 via `rclone serve s3`, SFTP via user `sshd`, each local on a random port with auth | `cargo test` (integration tests), `bootstrap.sh` binaries |
| D-Bus | daemon API and system services in a dedicated `dbus-run-session`; Notifications, UPower, NetworkManager, logind, UDisks2, Portal as D-Bus fakes via traits | `zbus`, fakes |
| GUI smoke | `QT_QPA_PLATFORM=offscreen`: app starts, screens load without QML errors, model bound, screenshot per screen | QML test, screenshot artifacts |
| manual | look & feel, hardware and session behaviour | Milestone Closing issue (§Manual Acceptance) |

"Integration" means: against real restic, in the latest version and, where behaviour depends on the version, also in 0.18.0 (section "restic Versions").

### restic Versions

- **Both versions** (0.18.0 and latest) only for tests where Kestic observes different behaviour that matters to Kestic: `prune` with text instead of JSON output, `forget` with missing IDs or with filters alongside IDs and the reasons in its JSON plan, `tag` with missing IDs, exit codes and `exit_error` JSON, error messages from restic or backend that Kestic classifies, progress lines of `backup --json` (0.18.0 sends many more with `seconds_remaining`), marking of the current key in `key list`, version check, and the repo format of the versions ([restic-integration.md](restic-integration.md)). Likewise tests of an AC whose test note names both versions.
- **Latest version only** for all other integration tests.
- The test itself states why it needs both versions: it fetches the binaries via `restic_versions::all(VersionDependent::…)` from `kestic-test-support` and states the reason; all others use `restic_versions::latest()`. Any new test touching one of the behaviours listed above belongs to `all`.
- `KESTIC_TEST_ALL_RESTIC_VERSIONS=1` runs every test against both versions (e.g. in CI).
- 0.19 has no dedicated code path in Kestic and is not tested.

## Real Dependencies Instead of Mocks Where Possible

- restic against temp repo. Once per test run and restic version, `kestic-test-support` creates a template repo (`restic init`, key with cheap scrypt parameters); tests copy it (`copy_template_repo`) and each copy gets its own password and repo ID. A real `restic init` runs only in tests that verify creating a repo.
- Tests that launch the `kestic` binary (GUI smoke, `kestic secret get`, tray with `--simulate-status`) require building with the Cargo feature `test-harness` (`cargo build --bin kestic --features kestic-gui/test-harness`, wired into `justfile`); without it, `find_kestic_binary` aborts with a hint.
- Test passwords and backend credentials are generated at runtime (`strong_password`: shell special chars, quotes, inner spaces, umlauts, emoji), never as literals in tests. Leak checks use `assert_no_secret`, which also finds masked forms and never prints the secret.
- REST backend: `rest-server` locally on a random port with auth.
- S3: `rclone serve s3` (since rclone 1.65, experimental; Ubuntu 24.04 ships 1.60.1 → `bootstrap.sh` downloads rclone itself and verifies SHA256; fallback if issues arise: Garage). MinIO is dropped: no prebuilt community binaries since late 2025, repo no longer maintained ([linuxiac](https://linuxiac.com/minio-with-yet-another-controversial-move/), [GitHub minio](https://github.com/minio/minio)).
- SFTP: `sshd` as a normal user on a random port with temp keys, terminated after the test.
- Secret Service: trait with in-memory implementation for unit tests + integration test in `dbus-run-session`; accepted fallback per spike: file backend behind the secret trait (Q5).
- Snapshots without summary (older restic versions): snapshot JSON as a fixture instead of an old binary.

## Test Isolation (Hard Rule)

Tests never touch real user data or configuration:

- `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR` set to a tempdir.
- `known_hosts` only via the paths passed by Kestic (P24): Kestic's own file under the tempdir `XDG_DATA_HOME`, `~/.ssh/known_hosts` under the tempdir `HOME`; in tests additionally `-F <test-ssh_config>` and `-o IdentitiesOnly=yes` (via `KESTIC_TEST_SSH_CONFIG`, only in builds with `test-harness`), because OpenSSH resolves `~` via `/etc/passwd`.
- Dedicated `dbus-run-session`; no access to real KWallet, real repos, or `~/.local/share/kestic`.
- Tests do not assume anything under `/etc/xdg/autostart`.
- Tests do not run as root (permission tests with `chmod 000` would otherwise be ineffective).

## Warning-Free Builds and Lints (NFR-12)

All build, lint, and smoke stages run without warnings (`cargo clippy --workspace --all-targets -- -D warnings`, C++ compiler for CXX-Qt/smoke helpers, `QT_QPA_PLATFORM=offscreen` without Qt/QML warnings on `stderr`, `.po` validation, `reuse lint`):

- **Fix root cause instead of silencing:** Resolve warnings through clean refactoring (e.g. context/options structs for many parameters, removing unused code, including third-party/system headers like KF6 in `gui/build.rs` via `-isystem` instead of `-I` so warnings in our own code stay active).
- **No suppressions:** No `#[allow(...)]`, `#![allow(...)]`, `#pragma`, QML filters, or `#[ignore]` to hide real warnings or tests.
- **Narrow exceptions:** Only permitted where an external interface forces the signature (e.g. `org.freedesktop.Notifications.Notify` with 8 D-Bus parameters in test fakes); never module-/crate-wide in production code.
- **Size limits without exception:** Function length via Clippy lint `too_many_lines` (threshold 150 lines in `clippy.toml`) and maximum file size of 1500 lines per `.rs`, `.qml`, and `.cpp` file under `src/` and `tests/` (excluding generated code; target corridor 400–1000 lines for test files, and new/renamed test files use domain names instead of `m<N>_` prefixes), checked by `just verify` per [architecture.md](architecture.md) §Code Structure.

## Reproducibility

`rust-toolchain.toml`, `Cargo.lock`, CXX-Qt version, `scripts/bootstrap.sh`: installs dependencies (apt, rustup) and downloads restic 0.18.0 and latest as well as `rest-server` verified (SHA256 + PGP) and rclone ≥ 1.65 (at least SHA256; PGP if the project publishes signatures — result in the spike report). Reuse the same download mechanism as FR-33.

## Lessons from Manual Acceptance (Decision 2026-11-20)

- Every finding from manual acceptance becomes an automated test where possible (name with `acceptance`; comment describes the tested behaviour, date and finding live in the commit message and the milestone's Closing issue).
- Fakes support not only the normal case but also **burst** (many signals in quick succession), **delay** (slow or missing response), and **errors** (typical restic messages like "no space left on device").
- Configs of **all previous versions** are kept as fixtures and loaded in a test (migration).
- Smoke screenshots are generated in **light and dark** (Breeze, Breeze Dark; DE and EN), with focused elements, plus text snapshots of visible texts (de/en). Accessible names are checked by smoke via Qt's accessibility interface (`QAccessible`, as exported over AT-SPI); automatic contrast checking follows if runtime stays reasonable. Orca remains a spot check in manual acceptance. Breeze High Contrast and an RTL locale (U16) are checked by a human in manual acceptance (M6-S09, AC-M6-09-7), not `just verify`.

## UI Statements Without an AC (Decision 2026-11-26, #223)

Every testable statement in [ui/](ui/index.md) (shortcuts, texts, states, actions, behaviour) has an AC in [verhalten/](verhalten/) or the marker "nach MVP" ([milestones/nach-mvp.md](milestones/nach-mvp.md)). A UI statement without an AC is never built and never tested. The review of every story that changes or implements `docs/spec/ui/` checks this rule (AC-M6-32-4). `just verify` automatically checks only milestone promises (AC-M6-32-5, Decision 2026-11-30): a line in `docs/spec/ui/` or [architecture.md](architecture.md) containing "ab M<n>", "in M<n>", or "from M<n>" names an AC ID or carries "nach MVP"; a line completed for an earlier milestone names its AC.

## Limits of Automation (Q8)

Logic, integration, and packaging are fully automatable. Not automatable and therefore verified via manual acceptance in the milestone's Closing issue: look & feel, closing the lid during a run, PowerDevil and Portal Inhibit (F9), real KWallet unlocking at login or KWallet without PAM, Plasma Autostart page (E11), hotspot detection, real network destination (e.g. NAS) or USB hardware, behaviour on the road, and live Orca screen reader, Breeze High Contrast, and RTL checks.

## Manual Acceptance

- **Definition vs tracking:** Manual ACs remain defined in `docs/spec/verhalten/<area>.md` marked `Test: manual` and are executed and tracked as open `- [ ]` test cards inside the milestone's **Closing issue** (`Closing: …`) on GitHub (linked from the Closing PR).
- **Never check off yourself:** Agents never tick `- [x]`; only the human maintainer checks off completed items directly on GitHub (recording commit/tag, system details, and observations). Agents and Leitstand read open checkboxes exclusively via the standard safe thread reader (`kestic-agent thread <closing-issue>` / `LEITSTAND_THREAD`).
- **Preparation and header data:** Before testing, ensure `just verify` is green, name the artifact (`cargo build --bin kestic` or `just deb` with path), and record tag/commit SHA as well as system details (OS, Plasma/Qt, restic version).
- **Test-card format** (per AC or small logical group):
  1. **AC ID & goal** – which risk or behaviour is tested.
  2. **Prerequisites** – `.deb`, test repository, clean config, or system setting (never endanger real user data; revert temporary system changes at the end).
  3. **Exact steps** – copyable commands and exact Plasma click paths (incl. `kcmshell6 <module>`).
  4. **Expected result** – precisely what should happen and what must *not* happen.
  5. **Feedback & cleanup** – concrete confirmation, terminal output, or screenshot to report, and reminder to reset changed settings.
- **Triage:** Classify every finding immediately as an **acceptance blocker** (fix before milestone completion) or a **follow-up issue** (non-blocking / separate scope).

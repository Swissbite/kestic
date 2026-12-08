---
name: kestic-restic-integration
description: Rules, invariants, and test-harness patterns for restic invocation, JSON parsing, exit-code mapping, restic version selection (0.18.0 + latest), SFTP/S3/REST test servers, key/metadata flows, and secret handling.
---

# Kestic Restic Integration & Test Harness Skill

Use this skill for all stories invoking `restic`, parsing `restic --json` output, handling locks/errors/signals, configuring destinations (Local, REST, SFTP, S3, generic), managing repository keys or metadata snapshots, or downloading/verifying restic binaries.

## Restic Versions & Integration Test Harness

- **Version selection (`test-support/src/restic_versions.rs`):**
  - Default to `kestic_test_support::restic_versions::latest()` (runs against the current restic binary, or both versions when `KESTIC_TEST_ALL_RESTIC_VERSIONS=1`).
  - Use `restic_versions::all(VersionDependent::…)` whenever a test exercises behaviour that differs between minimum `restic 0.18.0` and latest (`Prune`, `Forget`, `Tag`, `ExitCodes`, `ErrorText`, `BackupProgress`, `KeyList`, `VersionDetection`, `RepositoryFormat`, or `AcceptanceCriterion("…")`).
  - Resolve `rest-server` via `kestic_test_support::tools::rest_server_binary()`; never hardcode `/usr/bin/restic`.
- **Template repos:** Use `kestic_test_support::repo_template::copy_template_repo(restic, dir)` (per-run copy with fresh password and repo ID) and connect through production `ConnectExisting` (`ResticRig::local_repo`, `add_local_destination`, `M3Rig::add_backup`). Run real `restic init` only in tests verifying repository creation.
- **Secrets in tests:** Never write password or credential literals; generate with `kestic_test_support::password::strong_password()` (shell metacharacters, quotes, spaces, non-ASCII, emoji) and verify with `assert_no_secret` (which never prints the secret).
- **Key KDF cost:** `key add` / `key passwd` run restic's full KDF and restic tries every key on open; use them only in tests that specifically exercise key flows.
- **Local test servers** bind random free ports and clean up on `Drop`:
  - **REST:** `RestServerGuard` (`rest-server` from `bootstrap.sh`); `start_with_auth` generates credentials.
  - **S3:** `rclone serve s3` (`>= 1.65`) on random port; pass keys via `RCLONE_AUTH_KEY='"<key>,<secret>"'` (CSV-quoted), never `--auth-key` in argv.
  - **SFTP:** non-root `sshd` on random port with temporary host/user keys.

## Mandatory Command, Signal & Security Invariants

- **Secrets never in argv, logs, config, or command history (`NFR-02`):**
  - Repo password via `RESTIC_PASSWORD_COMMAND="kestic secret get <ziel-id>"` (never `RESTIC_PASSWORD` in steady-state runs).
  - Backend credentials (`RESTIC_REST_USERNAME`, `RESTIC_REST_PASSWORD`, S3/B2/env vars) only via child-process environment, never in repo URLs.
  - **Runtime password & key-flow files (`core/src/keys/files.rs`):** All `--password-file` / `--new-password-file` files (init/connect probes and `key add`/`remove`/`passwd` flows) live under `$XDG_RUNTIME_DIR/kestic/pw/pw-<pid>-<random>` (dir `0700`, file `0600` at creation, deleted unconditionally on `Drop`; stale files of dead PIDs cleaned at daemon start). Running key-flow markers live in `$XDG_RUNTIME_DIR/kestic/key-flows/key-flow-<destination-id>.json` without secrets. If `$XDG_RUNTIME_DIR` is missing, symlinked, or unusable, fail closed — **never** fall back to `/tmp`.
- **Single-PID `SIGTERM` before process-tree `SIGKILL` (`core/src/process/child_registry.rs`, `watchdog.rs`):**
  - On cancel, timeout, or daemon shutdown, send `SIGTERM` **only** to the `restic` child PID (never the whole process group), so transport children (`ssh`, `rclone`) remain alive while restic releases remote repository locks.
  - Record descendants before `SIGTERM` and escalate to process-group / descendant `SIGKILL` only if restic ignores `SIGTERM` past the grace period.
- **SSH / SFTP isolation, IDN & `pflag` CSV quoting (`core/src/destination/sftp.rs`, `NFR-07`, `P24`):**
  - Every SSH invocation passes explicit `-o UserKnownHostsFile=<path>` via `-o sftp.args=…`; in tests also pass `-F <test_ssh_config>` and `-o IdentitiesOnly=yes` (OpenSSH resolves `~` via `/etc/passwd`, not `$HOME`).
  - Normalize IDN/Umlaut hostnames to ASCII Punycode before SSH invocation and location-key comparison.
  - Quote `-o sftp.args=<args>` for Go `pflag` CSV parsing (restic parses `-o` values as CSV fields, so commas/quotes/spaces in paths or options must be CSV-quoted).
- **Tagging, metadata snapshots & key flows (`ADR-0006`, `FR-28`):**
  - Backup snapshots carry tag `kestic:<backup-id>`; metadata snapshots (`core/src/meta_snapshot.rs`, `core/src/adopt/`) carry `kestic-meta:<backup-id>` (`backup --stdin --stdin-filename kestic-meta.json --group-by tags`, retained with `forget --keep-last 10`).
  - Key lifecycle operations (`core/src/keys/`) add, switch, verify, and remove restic keys with recovery-kit support and crash-safe flow tracking (`key-flows/`).
  - Always pass `--group-by tags` to `backup` and `forget` so parent detection and retention work across host changes.
- **Safety flags:** Never pass `--retry-lock` (`P33`) or `--unsafe-allow-remove-all` (`FR-05`). Always pass explicit `--overwrite <never|if-newer|if-changed|always>` on `restore` (`NFR-08`) and `--no-lock` on dry-run previews (`forget --dry-run --no-lock`, `prune --dry-run --no-lock`, `P41`).
- **Scheduling priority & clock:** Backup runs use `nice` `10` and `ionice` idle class. Never call `SystemTime::now()` directly in `core/` or `daemon/`; inject `kestic_core::clock::Clock` (`P36`).

## Tolerant Parsing, Error Mapping & Release Verification

- All serde structs for `restic --json` must use `#[serde(default)]` and ignore unknown fields and `message_type` variants (`NFR-10`). Handle pre-0.17 snapshots without `summary` (`core/tests/fixtures/snapshot_pre_0_17_no_summary.json`).
- Map exit codes (`0`, `1`, `3`, `10`, `11`, `12`, unknown) and `exit_error` stderr JSON strictly per `docs/spec/restic-integration.md`. Tests checking `chmod 000` (`Exit 3`) must not run as `root`.
- Production builds hardcode GitHub releases URL and restic PGP fingerprint `CF8F 18F2 8445 7597 3F79 D4E1 91A6 868B D3F7 A907`; mock overrides live strictly behind Cargo feature `test-trust-anchor` (never in `.deb` builds).

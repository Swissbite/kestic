---
name: kestic-restic-integration
description: Rules, invariants, and test-harness patterns for restic invocation, JSON parsing, exit-code mapping, restic version selection (0.18.0 + latest), SFTP/S3/REST test servers, and key/metadata flows. Load when invoking restic, parsing restic JSON or exit codes, editing destination backends/keys/metadata, or writing restic integration tests.
---

# Kestic Restic Integration & Test Harness

## Restic Versions & Integration Test Harness

- **Version selection (`test-support/src/restic_versions.rs`):**
  - Default to `kestic_test_support::restic_versions::latest()` (runs both versions when `KESTIC_TEST_ALL_RESTIC_VERSIONS=1`).
  - Use `restic_versions::all(VersionDependent::…)` whenever behaviour differs between minimum `restic 0.18.0` and latest (`Prune`, `Forget`, `Tag`, `ExitCodes`, `ErrorText`, `BackupProgress`, `KeyList`, `VersionDetection`, `RepositoryFormat`, or `AcceptanceCriterion("…")`).
  - Resolve `rest-server` via `kestic_test_support::tools::rest_server_binary()`; never hardcode `/usr/bin/restic`.
- **Template repos:** Use `kestic_test_support::repo_template::copy_template_repo(restic, dir)` and connect through production `ConnectExisting` (`ResticRig::local_repo`, `add_local_destination`, `M3Rig::add_backup`). Run real `restic init` only in tests verifying repository creation.
- **Secrets in tests:** Generate with `kestic_test_support::password::strong_password()` (shell metacharacters, quotes, spaces, non-ASCII, emoji) and verify with `assert_no_secret` (which never prints the secret).
- **Key KDF cost:** `key add` / `key passwd` run restic's full KDF and restic tries every key on open; use them only in tests covering key flows.
- **Local test servers** (random free port, clean up on `Drop`):
  - **REST:** `RestServerGuard` (`rest-server` from `bootstrap.sh`); `start_with_auth` generates credentials.
  - **S3:** `rclone serve s3` (`>= 1.65`); pass keys via `RCLONE_AUTH_KEY='"<key>,<secret>"'` (CSV-quoted), never `--auth-key` in argv.
  - **SFTP:** non-root `sshd` with temporary host/user keys.

## Command, Signal & Runtime Invariants

- **Runtime password & key-flow files (`core/src/keys/files.rs`):** Keep `--password-file` / `--new-password-file` files under `$XDG_RUNTIME_DIR/kestic/pw/pw-<pid>-<random>` (dir `0700`, file `0600`, deleted on `Drop`; stale dead-PID files cleaned at daemon start). Keep secret-free key-flow markers under `$XDG_RUNTIME_DIR/kestic/key-flows/key-flow-<destination-id>.json`. If `$XDG_RUNTIME_DIR` is missing, symlinked, or unusable, fail closed — **never** fall back to `/tmp`.
- **Single-PID `SIGTERM` before `SIGKILL` (`core/src/process/child_registry.rs`, `watchdog.rs`):** Send `SIGTERM` **only** to the `restic` child PID (never the whole process group) so `ssh`/`rclone` stay alive while restic releases remote locks. Record descendants first and escalate to `SIGKILL` only past the grace period.
- **IDN & `pflag` CSV quoting (`core/src/destination/sftp.rs`):** Normalize IDN/Umlaut hostnames to ASCII Punycode before SSH invocation and location-key comparison. CSV-quote `-o sftp.args=<args>` for Go `pflag` parsing.
- **Tagging, metadata snapshots & key flows (`core/src/meta_snapshot.rs`, `core/src/adopt/`, `core/src/keys/`):**
  - Backup snapshots carry `kestic:<backup-id>`; metadata snapshots carry `kestic-meta:<backup-id>` (`backup --stdin --stdin-filename kestic-meta.json --group-by tags`, retained with `forget --keep-last 10`).
  - Always pass `--group-by tags` to `backup` and `forget` so parent detection and retention work across host changes.
  - Key lifecycle operations add, switch, verify, and remove keys with recovery-kit support and crash-safe flow tracking (`key-flows/`).
- **Safety flags & priority:** Never pass `--retry-lock` or `--unsafe-allow-remove-all`. Always pass explicit `--overwrite <never|if-newer|if-changed|always>` on `restore` and `--no-lock` on dry-run previews (`forget --dry-run --no-lock`, `prune --dry-run --no-lock`). Backup runs use `nice` `10` and `ionice` idle class.

## Tolerant Parsing, Error Mapping & Release Verification

- Use `#[serde(default)]` on all `restic --json` structs and ignore unknown fields and `message_type` variants. Handle pre-0.17 snapshots without `summary` (`core/tests/fixtures/snapshot_pre_0_17_no_summary.json`).
- Map exit codes (`0`, `1`, `3`, `10`, `11`, `12`, unknown) and `exit_error` stderr JSON strictly per `docs/spec/restic-integration.md`.
- Production builds hardcode the GitHub releases URL and restic PGP fingerprint `CF8F 18F2 8445 7597 3F79 D4E1 91A6 868B D3F7 A907`; mock overrides stay strictly behind Cargo feature `test-trust-anchor`.

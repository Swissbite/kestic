# restic Integration

Owner of all restic facts that Kestic uses (E14). Verified on 2026-11-15 with restic 0.19.1 against temp repos or in the [restic docs](https://restic.readthedocs.io/en/stable/), unless noted otherwise.

## Consequences for Kestic

Consequences for Kestic:

- **Exclude rules:** Globs, no regex; env variables only in exclude files → Kestic writes rules as an exclude file per backup. Negation does not work under wholly excluded folders → linter rule (FR-27) and hint in the editor (FR-02).
- **Integration:** CLI with `--json`, tolerant parser (NFR-10), explicit exit-code mapping (FR-37).
- **Locks (P41):** Previews (`forget`/`prune --dry-run`) with `--no-lock`; a stale lock only occurs on hard termination (SIGKILL, crash), and tests create it that way. Parallel backups per destination are possible; `forget`/`prune`/`check` are exclusive → queue per destination ([domain-model.md](domain-model.md)).
- **Empty mountpoint** yields exit 0 with an empty snapshot → pre-check (FR-29).
- **Keys:** Master key never changes → recovery kit as a separate, revocable key (FR-35).
- **Backends & releases:** Basis for onboarding ([architecture.md](architecture.md)) and download incl. signature verification (FR-33).
- **Minimum version 0.18.0** (errors as JSON, exit codes 10–12, `check --json`). Ubuntu 24.04 and derivatives (incl. TUXEDO OS, KDE neon) ship 0.16.4 → FR-33 is MVP.
- **Tested versions:** 0.18.0 (minimum version) and 0.20.0 (latest, `RESTIC_LATEST_VERSION` in `scripts/bootstrap.sh`); `just verify` runs integration tests against the latest version and runs tests with version-dependent behaviour (below: `prune`, `forget`, `tag`, exit codes, `exit_error`) additionally against 0.18.0 ([test-strategy.md](test-strategy.md) §restic-Versionen). 0.19 has no separate code path and is not tested.
- **Bugs in older restic versions** are fixed by restic, not Kestic. An example is restic/restic#22180, fixed in 0.20.0: a crafted snapshot with a symlink and folder of the same name causes `restore` to write outside the target. Kestic does not intercept such bugs; every supported version from 0.18.0 backs up and restores without a block, warning, or mandatory download. If the used version is older than the latest tested version, the “restic source” setting only shows the suffix “· recommended: <latest tested version>” (AC-M4-05-22).
- **Progress during backup:** The percentage is valid only once restic has finished scanning; until then Kestic shows no percentage (section “Progress During Backup”).
- **Result of a maintenance run:** removed snapshots from `forget --json`, freed space from restic 0.20.0 via `prune --json`, on older versions from the text line `total prune:` (only exception to “JSON only”, parsed tolerantly), error count from `check --json` (section “Maintenance”).
- **Source of Truth (E14):** This document owns all restic facts used by Kestic (exit codes, exclude semantics, versions), each with a date.

## Facts

### Exclude Patterns

- Globs per Go `filepath.Match` plus `**` as a full path component, **no regex** ([040_backup](https://restic.readthedocs.io/en/stable/040_backup.html)).
- Without a leading `/`, a pattern matches at every level: `.git` excludes all `.git` folders.
- Env variables are expanded in exclude **files** (`os.ExpandEnv`, `$$` for a literal `$`, `~` is not expanded), **not** in `--exclude` on the command line.
- Negation `!` re-includes, but **not below a wholly excluded folder**: `dir` + `!dir/inner` → nothing backed up; `dir/*` + `!dir/inner` → `inner` backed up.
- Further options: `--iexclude`, `--iexclude-file`, `--exclude-caches` (CACHEDIR.TAG), `--exclude-if-present <file>[:header]`, `--exclude-larger-than`, `--one-file-system`, `--skip-if-unchanged`.

### Credentials

- `RESTIC_REST_USERNAME`/`RESTIC_REST_PASSWORD` → REST credentials do not need to go into the repo URL. For REST destinations, Kestic removes inherited variables whose name starts with `RESTIC_REST_` from restic’s environment: username and password come only from the destination.
- `RESTIC_PASSWORD_COMMAND` fetches the repo password from any program (secret store, password manager). There is no `_COMMAND` variant for backend credentials.
- S3: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, optionally `AWS_DEFAULT_REGION`; repository `s3:<endpoint with scheme>/<bucket>[/<path>]`, e.g., `s3:https://s3.example.com:9000/backup`. Before setting its own values, Kestic removes every inherited variable whose name starts with `AWS_`, `RESTIC_AWS_`, or `MINIO_` (credentials, profile, role, region; restic also reads MinIO’s variables) from restic’s environment, both for runs and for connection tests: credentials come only from the password store (FR-08). If the bucket is missing, the connection test reports it by name (“Bucket ‹name› does not exist yet; Kestic will create it when adding the destination.”, note `bucket_missing`); `init` creates it when adding. The path inside the bucket contains no spaces, quotes, `#`, `?`, or `%`: restic parses the address as a URL and repeats it unquoted in the messages that Kestic evaluates; the form points this out.
- SFTP: Repository `sftp://<user>@<host>:<port>/<path>`; one slash after the host means “relative to home folder”, an absolute path needs two (`sftp://u@h:22//srv/repo`). restic passes the port to ssh itself. ssh options via `-o sftp.args="…"` (Kestic’s values: [architecture.md](architecture.md) “SFTP and Host Keys”).
- Kestic sets `RESTIC_PASSWORD_COMMAND`, `RESTIC_REPOSITORY`, and the backend variables itself. User variables from the generic form that collide with them (`RESTIC_PASSWORD*`, `RESTIC_REPOSITORY*`, `RESTIC_KEY_HINT`) or redirect the process (`PATH`, `HOME`, `LD_*`) are rejected by `core` (AC-M5-03-7). An already saved destination with `RESTIC_KEY_HINT` still loads; the variable never reaches restic, and on the next edit of the destination `core` rejects it.
- Likewise, `core` rejects variables that would redirect the program behind `RESTIC_PASSWORD_COMMAND` (`kestic secret get`): `XDG_*`, `DBUS_SESSION_BUS_ADDRESS`, `GCONV_PATH`, and `TMPDIR`.
- For generic-form destinations, Kestic removes inherited variables whose name starts with `B2_`, `AZURE_`, `IDENTITY_`, `MSI_`, `IMDS_` (Azure managed identity), `GOOGLE_`, `CLOUDSDK_`, `GCE_` (gcloud configuration and metadata server), `OS_`, `ST_` (Swift), `RCLONE_`, or `AWS_` (rclone reads them for an S3 remote) from restic’s environment, just like S3; it sets the destination’s configured variables afterwards.
- An `azure:` destination needs `AZURE_ACCOUNT_KEY`, `AZURE_ACCOUNT_SAS`, or `AZURE_FORCE_CLI_CREDENTIAL=true` (explicitly the user’s Azure CLI login), a `gs:` destination needs `GOOGLE_ACCESS_TOKEN` or `GOOGLE_APPLICATION_CREDENTIALS`, each configured on the destination itself (as a value or secret). Otherwise restic searches for credentials on its own (managed identity, Azure CLI, gcloud login, metadata server). Without one of these, the form, `AddDestination`, and `UpdateDestination` reject the destination; connection test (`credentials_not_entered`) and run end with the same message naming the variables, without starting restic. An existing config with such a destination continues to load (AC-M5-03-8).
- For every destination, Kestic removes inherited `RESTIC_TLS_CLIENT_CERT` and `RESTIC_CACERT` (client certificate with key, and CA certificate) from restic’s environment, like `RESTIC_PASSWORD_FILE`; a generic-form destination can configure them itself (AC-M5-03-9).
- “Secret” is preselected for a new variable when its name contains `KEY`, `SECRET`, `TOKEN`, `PASS` (including `PASSWORD`), `SAS`, or `CREDENTIAL` (P22).
- An `rclone:` URL with a secret parameter (name as for “Secret”, except file paths `*_file`, e.g., `pass=`, `token=`) is rejected by `core`, with the hint to enter the value as a secret variable (`secret_in_url`): the URL appears in the config and in the command.

### Integration & Locks

- Code lives under `internal/`, no documented library API. The documented interface is JSON output (`--json`, [075_scripting](https://restic.readthedocs.io/en/stable/075_scripting.html)): intended to be backwards-compatible, new fields/message types possible at any time, `prune` only outputs JSON from 0.20.0 (before that text output, section “Maintenance”), unknown exit codes = error.
- `backup` takes a non-exclusive lock (multiple backups to the same repo possible simultaneously); `forget`, `prune`, `check` take an exclusive lock and abort with exit 11 if a backup is running.
- Lock behaviour (verified 2026-11-15, restic 0.19.1): SIGTERM → restic cleans up and releases the lock; SIGKILL → lock remains, `restic unlock` removes it (process on the same host is no longer running). Such a leftover **exclusive** lock (e.g., from `check`) blocks subsequent `backup` and `forget` with exit 11 until `unlock` runs. The lock file contains system hostname, user, PID, and `exclusive`; `RESTIC_HOST`/`--host` only change the snapshot host, not the lock.
- `forget --dry-run` and `prune --dry-run` also take a lock and fail during a backup with exit 11; with `--no-lock` they run. `restore --dry-run` runs during a backup.
- `restore` on a read-only destination (`read_only = true`) passes `--no-lock`, because a read-only repository cannot create a lock file; on writable destinations, the non-exclusive lock is kept.

### Exit Codes & Missing Sources

- 0 ok, 1 error, 3 incomplete, 10 repo missing, 11 lock, 12 wrong password (for versions see section “Versions”).
- One of several sources missing → snapshot is created, exit 3. All missing → exit 1, no snapshot.
- **Trap:** empty directory, e.g., unmounted mountpoint → exit 0, snapshot with 0 B. Check before the backup itself.

### Hostname, Grouping & Tags

- Every snapshot stores the hostname (`--host` overrides, default `$RESTIC_HOST` or system hostname).
- `backup` (parent lookup) and `forget` group by `host,paths` by default. After a hostname change: `no parent snapshot found, will read all files` (full re-read) and `forget` forms separate groups → old snapshots are never cleaned up again.
- `forget` does **not** group by tags by default.
- Robust pattern: one unique tag per snapshot series and `--group-by tags` for `backup` and `forget`.
- `tag --remove <old> --add <new> <ids>` changes tags in one call; each modified snapshot receives a new ID, the old one is in the `original` field. Without snapshot IDs, `tag` modifies **all** snapshots in the repo: Kestic never calls it without IDs. `tag` takes the exclusive lock. If a named ID is missing (meanwhile removed via `forget`), restic 0.18 skips it with exit code 0, while restic 0.20 aborts and changes nothing; Kestic therefore re-lists snapshots right before `tag` and retries a failed call with the remaining IDs as long as some disappeared. `--group-by tags` groups by the entire tag set: a retagged snapshot with additional tags forms its own group.
- `dump --no-lock <snapshot-id> /kestic-meta.json` reads the document of a metadata snapshot (FR-49).

### Repo Identity and Migration

_Verified 2026-11-15, restic 0.19.1._

- Every repo has a unique **repo ID** (`restic cat config`, field `id`).
- If the repo directory is copied or reachable at a new URL or path (e.g., `rsync` to a new disk, NAS with a new IP), **repo ID and snapshot IDs remain the same**.
- `restic copy` into a new repo: **new repo ID and new snapshot IDs**; tags are preserved, each copied snapshot carries the source snapshot’s ID in `original`. A subsequent `backup` with `--group-by tags` finds its parent there. The keys are those of the target repo; old passwords or recovery keys do not work there.
- Repeated `copy` (A → B → C): `original` in C still points to the snapshot in A (restic does not overwrite a set `original`). Snapshots that were never copied have no `original`; therefore use “`original`, otherwise `id`” for matching.

### Retention (`forget`)

- `--keep-last/-hourly/-daily/-weekly/-monthly/-yearly n` (each also `unlimited`), `--keep-within <duration>`, `--keep-within-hourly/-daily/-weekly/-monthly/-yearly <duration>` (e.g., `1y5m7d2h`), `--keep-tag`.
- Time spans count **from the newest snapshot**, not from now.
- `--keep-daily 7` = the 7 most recent days **with snapshots** (further back if there are gaps); `--keep-within-daily 7d` = one per day of the last 7 calendar days.
- Rules apply per group and can be combined; if snapshots are insufficient for a time-span rule, the oldest is kept.
- `forget --dry-run` shows the reasons per snapshot (“Reasons”). `--unsafe-allow-remove-all` allows deleting all snapshots of a group.

### Keys & Master Key

- A repo can have multiple keys (`key add/list/passwd/remove`); each protects the same **master key**, which never changes ([design.rst](https://github.com/restic/restic/blob/master/doc/design.rst)).
- Test: add extra key → change password of main key → extra key still opens the repo, old password yields exit 12, master key identical.
- **Consequence:** A password change does not lock out anyone who already had the master key; that is only possible with a new repo + `copy`. A separate, revocable recovery key is therefore no less secure than a kit tied to the password.

### Backends

- Native: Local, SFTP (needs `ssh`), REST server, S3 and compatible, Swift, B2, Azure, GCS. rclone needs the `rclone` binary.
- Docs order: Local, SFTP, REST, S3, MinIO, S3-compatible, Wasabi, Alibaba OSS, Swift, B2, Azure, GCS, rclone ([030_preparing_a_new_repo](https://restic.readthedocs.io/en/stable/030_preparing_a_new_repo.html)).
- Docs advise against repos on CIFS/SMB shares (compatibility issues with older kernels).

### Releases & Verification

- Release assets: `restic_<v>_linux_amd64.bz2`, `restic_<v>_linux_arm64.bz2`, `SHA256SUMS`, `SHA256SUMS.asc`.
- Signing key fingerprint: `CF8F 18F2 8445 7597 3F79 D4E1 91A6 868B D3F7 A907` ([020_installation](https://restic.readthedocs.io/en/stable/020_installation.html)).
- `self-update` only in official release builds. Kestic does not use it: updates of the app-managed restic go through the same download as initial installation so there is one trust anchor and one testable path ([architecture.md](architecture.md) “restic Provisioning”).
- **[verified: 2026-11-23, restic 0.20.0, gpgv 2.4.8]** `releases/latest` of the GitHub API lists only published releases without drafts or pre-releases (GitHub docs “Get the latest release”; the response for v0.20.0 had `draft: false` and `prerelease: false`). Asset downloads redirect: `github.com/restic/restic/releases/download/v0.20.0/SHA256SUMS` responds with `302` to `release-assets.githubusercontent.com`. `gpgv --keyring <exported key> --status-fd 1 SHA256SUMS.asc SHA256SUMS` reports `[GNUPG:] VALIDSIG CF8F18F2844575973F79D4E191A6868BD3F7A907 2026-11-19 … CF8F18F2844575973F79D4E191A6868BD3F7A907`; the last field is the primary key’s fingerprint. `SHA256SUMS` and `SHA256SUMS.asc` from 0.20.0 are stored as fixtures in `core/tests/fixtures/m5/`.

### Progress During Backup (`backup --json`)

_Verified 2026-11-20 in the source code of restic 0.18.0 and 0.19.1 (`internal/ui/backup/progress.go`, `json.go`; logic identical in both versions) and in a real incremental run (0.19.1, 28 s, ~288 GB, 166,000 files)._

- restic scans files and backs up concurrently. `total_files` and `total_bytes` of the `status` lines grow until scanning finishes. `percent_done` is `bytes_done / total_bytes` and can therefore drop (observed: 100 % → 88.6 % → 100 %).
- restic only sets `seconds_remaining` once scanning has finished and only at a rate above 1 KiB/s. The value is an integer and is omitted at 0 (`omitempty`). When it is missing, scanning is still running, or less than 1 s remains, or the rate is too low. In the observed run, scanning finished after 25 s, yet `seconds_remaining` never appeared.
- A dedicated “scan finished” signal (`verbose_status` with `action: scan_finished`) exists only with `-vv`. In that mode restic writes one line per file, even for unchanged ones.
- `data_added` appears only in `summary`, not in `status`.

Consequences for Kestic:

- A run is in phase `scanning` until the first `status` line with `seconds_remaining > 0` arrives. Thereafter it remains in `scan_finished` until the end; a later absence of `seconds_remaining` does not switch back.
- In `scanning`, Kestic shows no percentage, only the scanned amount (`bytes_done`, `files_done`).
- In `scan_finished`, Kestic shows `percent_done`, never smaller than the last shown value, and remaining time from `seconds_remaining` when present.
- If a run ends before `seconds_remaining` arrives (common on fast incremental runs), it stays in `scanning` until the end. The newly written amount is shown on the card after the run from `summary.data_added`.
- Backup runs execute without `-vv` (too much output); `-vv` only for dry-run. Restore runs with `-vv` to count restored files.

### Maintenance (`forget`, `prune`, `check`)

_Verified 2026-11-21 with restic 0.18.0 and 0.19.1 on real temp repos; outputs as fixtures in `core/tests/fixtures/` (`forget_remove_two_restic_*.json`, `prune_restic_*.txt`, `check_summary_restic_*.json`). `prune --json` verified 2026-11-22 with restic 0.20.0 on real temp repos (with and without repacking), fixture `prune_restic_0.20.0.json`._ _`forget <id…>` verified 2026-11-27 with restic 0.18.0 and 0.20.0 on real temp repos (M6-S17)._

- `forget --json` writes one line with a JSON array of groups; each group has `keep`, `remove` (snapshots, otherwise `null`), and `reasons`. `forget` does not report freed space. If no snapshot matches the filter, `forget --dry-run --json` writes nothing (no `[]` line) and exits with exit 0.
- `forget --json <id…>` (snapshots by ID, without rules) writes nothing to stdout in 0.18.0 and 0.20.0; which snapshots were removed is only in the passed IDs.
- Filters (`--tag` etc.) together with IDs: 0.18.0 reports `Ignoring "filters": explicit snapshot ids are given`, ignores the filter, and removes the IDs (exit 0); 0.20.0 aborts with `explicit snapshot ids are given` (exit 1) and removes nothing.
- An ID that does not (or no longer) exist: 0.18.0 reports `Ignoring "<id>": failed to load snapshot …`, removes the remaining IDs, and exits with exit 0; 0.20.0 exits with exit 1 and removes none of the passed IDs.
- `prune` up to 0.19.x has no JSON: even with `--json` it writes the same text output to stdout. The summary contains the line `total prune: <n> blobs / <size>` (plus `remaining:` and `unused size after prune:`); `<size>` is `<n> B` or a number with three decimal places and `KiB`, `MiB`, `GiB`, or `TiB` (factor 1024), identical in 0.18.0 and 0.19.1.
- `prune --json` from 0.20.0 writes a `summary` line instead of text output: `{"message_type":"summary","blobs":{…},"bytes":{…},"packfiles":{…}}`. `bytes.remove_total` (= `bytes.remove` + `bytes.repack_remove`) is the size reported by the `total prune:` text line, in bytes; Kestic uses only this field. Other fields of `bytes` include `used`, `unused`, `total`, `repack`, `remaining`, `remaining_unused`.
- `check --json` writes a `summary` line: `{"message_type":"summary","num_errors":0,"broken_packs":null,"suggest_repair_index":false,"suggest_prune":false}`. Backup summaries also carry `message_type: "summary"`, but no `num_errors`.

Consequences for Kestic:

- Retention in two calls (decision “Retention without multi-tags”, AC-M6-17-1 to -17-4): plan `forget --tag kestic:<backup-id> --group-by tags --keep-… --dry-run --no-lock --json` (same call as the preview), build the removal list excluding any snapshot whose `kestic:` tags are not solely the backup’s own, then run a single `forget <id…>` with full IDs and without filters; if the list is empty, no `forget`. Kestic reads the plan from the JSON line before secret redaction. Known limit: all IDs are on one command line (65 bytes per ID); from roughly 30,000 snapshots to remove in one run, `forget` does not start (`E2BIG`), the run ends with `Warning` and “forget pending” and removes nothing.
- Removed snapshots per backup: number of IDs passed to a successful `forget <id…>` (0 without `forget`). If another computer already removed a planned snapshot between plan and `forget`, 0.18.0 counts it (exit 0); on 0.20.0 `forget` fails and the next run re-plans.
- Freed space: From restic 0.20.0, Kestic starts the real `prune` as well as the deletion preview `forget --prune --dry-run --no-lock <id…>` with `--json` and reads `bytes.remove_total` from the `summary` line; unknown fields are ignored. On 0.18.x and 0.19.x it stays without `--json`, and Kestic parses the `total prune:` line tolerantly (fractional part truncated). The maintenance preview (`prune --dry-run --no-lock`) remains without `--json` in all versions. If the result is missing or unreadable (different version, different unit, missing field), there is no number and no error; the run stays `ok`.
- Targeted deletion by ID (`#385`): Before `forget <id…>`, Kestic re-lists the snapshots under an exclusive lock and aborts if a confirmed ID is missing or is not a configured backup snapshot (prevents the differing behaviour of 0.18.0 exit 0 vs. 0.20.0 exit 1 on missing IDs). Against `--append-only`, `restic 0.18.0` `forget --json` sometimes exits with exit 0 despite `403 Forbidden` / `unable to remove snapshot` in the output; Kestic checks for this refusal as `AppendOnly` even on exit 0 before `prune` starts.
- Verification: only a `summary` line with `num_errors` counts as a `check` result.

### Reading and Restoring Snapshots (`snapshots`, `ls`, `find`, `diff`, `restore`)

_Verified 2026-11-22 with restic 0.18.0 and 0.19.1 on real temp repos; later confirmed in integration tests against 0.18.0 and 0.20.0._

- **Target path:** `restore --target T` creates the full absolute path under `T` (`T/home/user/docs/a.txt`). With `<snapshot>:<folder>` (e.g., `abc123:/home/user/docs`), the contents land flat in `T`; `--include` is then relative to that folder. `..` in folder and include is normalized by restic. An unknown folder is an error (JSON `exit_error`, “path … not found”).
- **Ancestors:** In folder mode, restic touches nothing outside `T`. Without a folder, it reports every ancestor folder (`/`, `/home`, …) as `restored` and sets their metadata.
- **Target folder:** A missing target folder is created (even nested); an existing, non-empty one is merged.
- **Dry run:** `restore --dry-run --json -vv` writes per entry `{"message_type":"verbose_status","action":"restored|updated|unchanged|deleted","item":…,"size":n}` and at the end `summary` (`total_files`, `files_restored`, `files_skipped`, `files_deleted`, `total_bytes`, `bytes_restored`, `bytes_skipped`); identical in 0.18.0 and 0.19.1. Without `-vv`, per-entry lines are omitted. Folders, symlinks, and hard links appear with `size` 0 and no type field; `files_restored` includes folders. `deleted` only occurs with `--delete`. Dry run accepts `--no-lock`.
- **Action per mode** (existing file with differing content): `never` → `unchanged`; `if-changed` → `updated`; `if-newer` → `updated` only if the file in the snapshot has a newer mtime, otherwise `unchanged`; `always` → `updated`. An **identical** file is `unchanged` in all modes; a new file is `restored`.
- **Consequence:** Under `never`, “kept” (differing, remains) and “identical” cannot be distinguished. Separating them works with a second dry run using `--overwrite always`: `updated` there and `unchanged` in the first = “kept”; `unchanged` in both = “identical”.
- **Include:** `--include` is a glob. `*`, `?`, `[`, and `\` must be escaped with `\`. Unescaped `[x].txt` matches nothing and exits with exit 0 (`summary` without numbers); a pattern with no matches is not an error. Newlines and leading `-` in names are harmless (paths start with `/`). The folder in `<snapshot>:<folder>` is literal, not a glob.
- **Owner:** A snapshot with a foreign uid can be restored as a normal user without error or warning and with exit 0; the files then belong to the restoring user. restic does not report this. `--ownership-by-name` exists from 0.19.0 and is only useful as root.
- **Hard links and symlinks:** Hard links in the snapshot remain hard links (after restore, the names share an inode). `ls --json` reports no link count (no `links` field, 0.18.0 and 0.20.0), only `inode`. When overwriting a target file that has another hard link outside the target, restic replaces it instead of writing through: the other name keeps the old content, the link breaks. Symlinks are restored as symlinks, not dereferenced. A symlink in the target folder where the snapshot has a folder is replaced by a real folder even with `--overwrite never`; where the snapshot has a file, it stays under `never` and is replaced under `always`. The dry run reports both as `restored`; restic never writes through the link (verified 2026-11-22, 0.18.0 and 0.20.0).
- **File over non-empty folder:** If the snapshot has a file where the target has a non-empty folder, restic attempts to replace the folder wherever the dry run reports the file as `restored` or `updated`: always with `always` and `if-changed`, and with `if-newer` if the file in the snapshot is newer than the folder. Then the run fails with exit 1 (`remove …: directory not empty`), the folder and its contents remain, but restic sets the file’s permissions and modification time on the folder (e.g., `0700` becomes `0644`, its contents become unreadable); for a symlink in the snapshot, the run fails and the folder remains unchanged. If the dry run reports `unchanged` (`never`, `if-newer` with older file), restic leaves the folder unchanged and exits with exit 0. A file with additional hard links in the snapshot fails in every mode: restic creates the other name as a hard link to the folder (`link …: operation not permitted`). Verified 2026-11-23 with 0.18.0 and 0.20.0 (all four modes; file, symlink, and hard link; older and newer file), both identical.
- **Existing folders at target:** A snapshot folder already present at the target is reported as `restored` by the dry run in every mode; restore sets the folder’s permissions and modification time to those from the snapshot, even with `--overwrite never` (e.g., a `0700` folder becomes `0755`). It leaves the target folder itself untouched. Verified 2026-11-23 with 0.20.0.
- **Repository under target:** If a snapshot contains a destination’s repository (e.g., a home-folder backup containing the repository) and it lies under the target folder, a restore writes into the live repository: forgotten snapshots return, an old lock comes back to life (verified with 0.20.0).
- **Non-UTF-8 names:** restic shows such bytes as U+FFFD in `ls`; an `--include` with that name does not match the file.
- **Links in dry run:** A symlink and a file with additional hard links are reported by the dry run with `always` and `if-changed` as `restored`, even if the same entry exists at the target; with `never` as `unchanged`. `ls --json` reports no link target (verified 2026-11-23, 0.18.0).
- **`--target` as text:** A target path with non-UTF-8 bytes reaches restic only lossily (U+FFFD); restic then creates a different folder.
- **Single path:** `ls <snapshot> <path>` with a file returns the file as the first node; from this Kestic reads whether a single selected entry is a folder. `ls --recursive <snapshot> <folder>` lists the entire subtree.
- **Snapshot of relative paths:** `restic backup src` (relative) stores `paths: ["/abs/src"]`, whereas the tree holds `/src`; `<id>:/abs/src` fails with “path … not found”. Kestic therefore takes ancestor and original location from the tree, never from `paths`.
- **`ls --json`:** First line `{"message_type":"snapshot","struct_type":"snapshot",…}`, then per entry `{"message_type":"node","struct_type":"node","name","type":"file|dir|symlink","path","size","mode","permissions","mtime","uid","gid","inode",…}`. `ls <snapshot> <folder>` lists **one level** (the folder itself is the first node); **without a folder argument, restic lists the entire tree recursively**. A missing folder yields exit 0 with no nodes and is indistinguishable from an empty one. `ls <snapshot>:<folder>` returns paths relative to the folder.
- **`find --json`:** A JSON array `[{"snapshot","hits","matches":[{path,type,size,mtime,…}]}]`; without matches, `[]` and exit 0. `--tag`, `--host`, `--path` filter. `--tag a,b` is AND, multiple `--tag` flags are OR.
- **`diff --json A B`:** Lines `{"message_type":"change","path","modifier"}` and one `statistics` line (`changed_files`, `added` and `removed` with `files`, `dirs`, `bytes`, …). `modifier` is `+` or `-` or a sequence of the letters `T`, `M`, `U`, and `?` that restic combines for a path (e.g., `M?`: content changed with identical metadata, “bitrot”; `TU`). restic only reports `U` with `--metadata`. Folders carry a trailing `/`. Identical snapshots yield only `statistics` with zeroes and exit 0. A modified hard-link partner appears as an additional `M`.
- **`snapshots --json`:** An array, **oldest first**. `summary` (only for snapshots created with ≥ 0.17) contains `data_added`, `data_added_packed`, `files_new`, `files_changed`, `files_unmodified`, `total_files_processed`, `total_bytes_processed`. Per snapshot, `username`, `uid`, `gid`, `hostname`, `program_version` are included. `latest` as a snapshot ID is ambiguous.

Consequences for Kestic:

- Kestic always passes snapshots with the full ID, always calls `ls` with a folder argument, and always starts `restore` as `<snapshot>:<common ancestor of selection>` (for a single selected folder at the original location, the folder is its own ancestor without `--include`; for “new folder” or a chosen folder, it is its parent folder with escaped `--include=/<name>`). `--target` is that folder for “new folder” or a chosen folder, and for the original location the (mapped) ancestor, never `/`. Each selected entry is passed as its own escaped `--include=<pattern>` argument.
- Every `restore` call explicitly sets `--overwrite` (restic default is `always`); `if-newer` is decided by restic alone, Kestic does not compute mtimes.
- The preview reads `action` per entry and does not count via `summary.files_restored` (which includes folders). An empty result (exit 0, no numbers) is a warning, never `ok`.
- restic does not report owners and hard links; Kestic derives the notices itself (snapshot uid vs. user uid; hard links from the same `inode` appearing multiple times in the preview’s recursive `ls` and from `st_nlink > 1` on the existing target file). An entry reported by the dry run as `restored` even though something already exists at the target (`lstat`) counts as “overwritten”; a symlink there yields the note `symlink_in_target`.
- The preview only counts entries that are not folders in the recursive `ls`; the run itself runs with `-vv` and detects folders after writing at the target. An empty selection restores the common folder of the snapshot paths if the tree holds it, otherwise `/`. The preview’s recursive `ls` reads only the selected entries (`restic ls --recursive <id> <entry>…`), or without selection the restored folder. Folders between the restored folder and a selected entry are created by restic and reported in the dry run. If at the target there is no real folder in their place, the dry run does not distinguish the cases, but the run does: restic follows a symlink to a folder higher up and writes into another folder; it replaces a symlink or a file at the folder containing a selected entry; on a file, dangling symlink, or symlink loop higher up, the run fails with exit 1 (the dry run already fails on a loop); if the same folder is both (parent folder of a selected entry and higher up above another), the run fails partway through and replaces the symlink. The preview does not count these folders and rejects a target where any of them is not a real folder (`invalid_target` with that path) before a dry run executes. A symlink at or below a selected folder is replaced, never written through (as without selection). Verified 2026-11-23 with 0.18.0 and 0.20.0. The note `nothing_selected_matches` is emitted only if the dry run reports no entries; selected folders without files are created by restic. An original location with ancestor `/` or outside `paths` requires a chosen folder (`needs_user_choice`). A preview where the snapshot has a file at a location that holds a non-empty folder at the target rejects the target if the run would fail there (the dry run writes the file, or it has additional hard links in the snapshot); nothing is written. Otherwise the file counts as “kept” and the folder remains unchanged. A selection with U+FFFD in its name is rejected by the daemon with `InvalidInput` before restic runs; the GUI states the reason and offers the folder. A target whose real path is not UTF-8 is rejected by the daemon. Both preview rejections carry `error_kind` `invalid_target` with the affected folder. If a local destination’s repository lies under the target and the selected entries (per recursive `ls`) reach into it, the preview reports `inside_repository` without a dry run; there is no `--exclude` exclusion for this. A snapshot folder already existing at the target is reported by the preview with the note `folder_metadata_reset`.
- The order of the snapshot list (newest first) is established by the daemon. A missing folder in `ls` is detectable from the first node, not from the output alone.
- **Known limitations of restore** (verified 2026-11-24 with 0.18.0 and 0.20.0):
  - If a FIFO, socket, or device lies at the target where the snapshot has a file, restic hangs when opening it and does not respond to SIGTERM there; the preview therefore rejects such a target before any dry run (`invalid_target`). Cancellation remains SIGTERM.
  - If the daemon terminates unexpectedly (crash, `SIGKILL`), `PR_SET_PDEATHSIG(SIGTERM)` (armed on `ChildRegistry`'s process-lifetime spawner thread via `kestic-pdeathsig`) delivers `SIGTERM` to started `restic` children—including `restore`, `backup`, `maintenance`, `mount`, and probes—so `restic` stops promptly and can release repository locks and unmount idle FUSE mounts while `ssh`/`rclone` transport children stay alive during teardown (`AC-M6-65-1`, `AC-M6-65-2`). `kestic-pdeathsig` also sets `SIGPIPE` to `SIG_IGN` in `pre_exec` so when Linux closes stdout/stderr pipes (`exit_files`) before delivering `PR_SET_PDEATHSIG` (`exit_notify`), children receive `EPIPE` instead of dying on `SIGPIPE` before their `SIGTERM` cleanup runs. `core` stays free of `unsafe`. Known Linux and Go runtime boundaries: normal daemon shutdowns drain pipes and release repository locks cleanly, whereas on daemon `SIGKILL` the Go runtime ignores inherited `SIG_IGN` on `stdout`/`stderr` (`dieFromSignal(SIGPIPE)`)—`restic` still exits promptly without creating a snapshot, and if Go's `SIGPIPE` wins the race before `SIGTERM` finishes unlocking, Kestic's `P16` stale-lock detection and `UnlockDestination` recover cleanly; `PR_SET_PDEATHSIG` is cleared across `execve` if a custom `restic` binary carries setuid or file capabilities; `PR_SET_PDEATHSIG(SIGTERM)` sends a single `SIGTERM` without `SIGKILL` escalation (so a child with inherited `SIG_IGN`/blocked `SIGTERM`, stopped with `SIGSTOP`, or hung on a FIFO/socket/device remains running); the forked child inherits the daemon's `signal-hook` `SIGTERM` handler until `execve()` resets caught signals to `SIG_DFL`, leaving a narrow window between `getppid()` and `execve()`; and a busy FUSE mount stays mounted because startup cleanup only removes empty unmounted directories.
  - Between the last target check (right before starting restic) and writing, the target can still change; this cannot be closed without support from restic. Right before starting, Kestic re-checks only the selected entries without the snapshot tree: a parent folder that is no longer a real folder, a FIFO, socket, or device in their place, a repository or Kestic folder that they contain or lie inside, and a target inside a Kestic folder. Whatever appears below a selected folder or during a full-folder restore after the preview is checked only by the preview.
  - Target checks compare resolved paths (symlinks resolved), not device and inode: a bind mount or a second mount of the same filesystem at another path turns a repository or a Kestic folder into a folder they do not recognize as such.
  - The note `hard_links_affected` compares inodes in the snapshot tree; `restic ls --json` provides no device number, so the note may appear for a snapshot spanning multiple filesystems even when files are not linked.
  - Run counts can differ from preview counts: restic reports `restored` (not `updated`) when replacing a symlink or an entry of another type; the run counts that as new, the preview as overwritten. The run only counts files that exist at the target after the message (restic also reports a file it could not write as `restored`).
  - Each selected entry becomes one `--include`; together at most 512 KiB are allowed (above that `InvalidInput`) so the invocation stays below the argument limit.
- `diff` runs without `--metadata`: comparison shows content and type changes (new / modified / removed). Known limitation: snapshots differing only in permissions or timestamps yield “No differences”. For combined letters, the most significant decides (`?` before `T` before `M`).
- For foreign and orphaned snapshots, Kestic only calls `snapshots`, `ls`, `find`, `diff`, and `restore`, never `tag`, `forget`, or `rewrite`.

### Versions

| Feature | from version |
| --- | --- |
| Negative excludes `!`, `diff --json` | 0.13.0 |
| Repo format v2 / compression | 0.14.0 |
| `rewrite` | 0.15.0 |
| `restore --json` | 0.16.0 |
| `RESTIC_REST_USERNAME`/`_PASSWORD` | 0.16.1 |
| `backup --skip-if-unchanged`, `restore --overwrite/--delete/--dry-run`, `ls --ncdu`, `version --json`, exit 10 / 11 | 0.17.0 |
| Exit 12 | 0.17.1 |
| `check --json`, `tag --json`, fatal errors as JSON (`exit_error`) | 0.18.0 |
| Exit 3 also for missing source paths | 0.19.0 |
| `prune --json` | 0.20.0 |

Sources: [CHANGELOG](https://github.com/restic/restic/blob/master/CHANGELOG.md), [Repology](https://repology.org/project/restic/versions), [Launchpad](https://launchpad.net/ubuntu/+source/restic), [packages.debian.org](https://packages.debian.org/search?keywords=restic).

| Distribution (as of 2026-11-15) | restic |
| --- | --- |
| Ubuntu 26.10, Debian sid, Fedora 43/44, Arch, openSUSE Tumbleweed | 0.19.1 |
| Ubuntu 26.04 LTS | 0.18.1 |
| Debian 13, openSUSE Leap 15.6 (Backports) | 0.18.0 |
| Ubuntu 24.04 LTS and derivatives (Mint 22.3, KDE neon, Pop!_OS, Zorin OS 18.1, elementary OS 8.1, TUXEDO OS) | 0.16.4 |
| Debian 12 | 0.14.0 |

Debian testing (“forky”) currently has no restic, Debian 13 no backports.

### External Changes (Shell Path)

When the repository is modified directly with `restic` via the documented shell path, Kestic tolerates the following interventions and reacts on the next read or run as described:

- **`rewrite`** (verified manually on 2026-12-02 with restic 0.20.0 and in integration tests against 0.18.0 and latest): Rewritten snapshots return with a new ID; `original` points to the replaced ID, tags (`kestic:<backup-id>`) and `time` are preserved, and the metadata snapshot (`kestic-meta:<backup-id>`) remains unchanged unless the exclude filter matches `/kestic-meta.json` (if a pattern like `*.json` or `/kestic-meta.json` matches, restic rewrites it as an empty metadata snapshot without `/kestic-meta.json`). Kestic keeps assigning the snapshot to the backup; the “backed up” check continues to recognize it as present via `original` (after repeated `rewrite` — which overwrites `original` to the intermediate ID — via the timestamp within the ±2-minute run window, where another rewritten/retagged snapshot of the same backup in the same time window also counts), and subsequent `backup` and `forget` runs (`--group-by tags`) continue normally.
- **`tag`**: Every actual change of tags creates a new snapshot with `original` set (an already-set `original` is preserved; a call without changes leaves the ID unchanged) and the same `time`.
  - **Foreign tags added or removed:** If `kestic:<backup-id>` remains the only `kestic:` tag, the snapshot stays assigned to the backup and is recognized as present; however, because `--group-by tags` groups by the entire tag set, a snapshot with an additional tag forms its own group during `backup` and `forget`.
  - **`kestic:<backup-id>` removed or second different `kestic:` tag added:** The snapshot loses its unique assignment and appears under “unassigned” (`unassigned`). If `kestic:<backup-id>` is replaced by exactly one other, unconfigured `kestic:` tag, it appears under “orphaned” (or “adoptable” if a matching `kestic-meta:` snapshot exists). If it was the snapshot of the last success, the next snapshot list marks it as missing (`last_snapshot_missing`). An empty `kestic:` tag keeps the assignment, but prevents deletion by retention; an additional `kestic-meta:<id>` treats it as a metadata snapshot.
  - **`kestic:<backup-id>` added:** A previously untagged snapshot is assigned to the corresponding backup, provided it carries no further `kestic:` tag.
- **`key add` / `key remove`**:
  - A foreign key added or removed externally leaves Kestic’s saved password untouched; all actions (`snapshots`, `backup`, etc.) continue running. If the key of a stored recovery kit is removed externally, the config keeps the kit marker (`KitHint::HasKit`) until a new kit is created (during replacement, the missing key counts as no longer present); this does not trigger a separate metadata run, and the next metadata snapshot records `recovery_key_id: null`.
  - If **Kestic’s own key** is removed externally, the next access to the repository fails with exit 12 (`WrongPassword` for snapshot lists and runs); a backup run also sets `password_rejected` on the destination, whereupon the UI offers “Update saved password…” to store a remaining password in Kestic.
- **`forget`**: If an external `restic forget` removes the snapshot of the last successful run, the next snapshot list detects it as missing (`AC-M6-42-1` (d)–(g); overall status becomes `Warning`, the scheduler catches up on the next tick, except for “manual only”).

## Error Mapping (FR-37)

Unknown exit codes are treated as errors (NFR-10).

| Case | Status | Text (DE) | Text (EN) | Action |
| --- | --- | --- | --- | --- |
| Exit 0 | `ok` | – | – | – |
| Exit 1 (generic) | `Error` | «Backup-Befehl fehlgeschlagen» | «Backup command failed» | – |
| Exit 1 (DNS error) | `Error` | «Name des Ziels nicht gefunden (DNS)» | «Destination name not found (DNS)» | – |
| Exit 1 (backend auth error) | `Error` | «Anmeldung am Ziel fehlgeschlagen» | «Login to the destination failed» | – |
| Exit 1 (destination unreachable) | `Error` | «Ziel nicht erreichbar» | «Destination unreachable» | – |
| Timeout (`not_responding`) | `Error` | «Der Server antwortet nicht. Prüfen Sie die Adresse und testen Sie erneut.» | «The server does not respond. Check the address and test again.» | – |
| Exit 3 | `Warning` | «Gesichert – bis auf einige Dateien, die Kestic nicht lesen durfte.» | «Backed up – except some files that Kestic could not read.» | “Add to exclude rules…” (F4) |
| Exit 10 | `Error` | «Repository fehlt» | «Repository is missing» | – (in “Edit connection”, a missing repo can be re-initialized) |
| Exit 11 | transient → `pending` + backoff (`backup`) or `Warning` + “forget pending” (`forget`) (P2, F2) | «Repository ist gesperrt» | «Repository is locked» | “Release Lock…” (`unlock_repository`, FR-19, P16) |
| Exit 12 | `Error` (permanent, immediate alert, F2) | «Gespeichertes Passwort stimmt nicht überein» | «Saved password does not match» | “Update saved password…” replaces “Back up now”; “Back up now anyway” in the ⋮ menu |
| Unknown code n | `Error` | «Unbekannter Fehler (Code %1)» + Rohmeldung (P6) | «Unknown error (code %1)» + raw detail (P6) | – |
| JSON `exit_error` (from 0.18.0) | as exit code | Meldung aus `exit_error` (nach Fall eingeteilt) | Message from `exit_error` (classified per case) | per case |
| SFTP: `Host key verification failed` | `Error` (permanent, F2) | «Unbekannter Server» bzw. «Der Server meldet sich anders als bisher» (AC-M5-01-4, AC-M5-01-7) | «Unknown server» / «The server identifies itself differently than before» | Test connection; on changed key “Confirm Key Again…” if the old entry is only in Kestic’s own file (AC-M6-62-5), otherwise – |
| SFTP: `Permission denied (publickey…)` | `Error` (permanent, F2) | «Der Server hat die Anmeldung mit Ihrem SSH-Schlüssel abgelehnt. Kopieren Sie Ihren öffentlichen Schlüssel mit ssh-copy-id auf den Server oder laden Sie den Schlüssel in den ssh-agent. Testen Sie danach erneut.» | «The server rejected the login with your SSH key. Copy your public key to the server with ssh-copy-id, or load the key into the ssh-agent. Then test again.» | – (hint about `ssh-copy-id` and ssh-agent) |
| restic too old / not found | blocking | «restic %1 ist zu alt; Kestic benötigt mindestens %2» bzw. «restic nicht gefunden; mindestens %1 erforderlich» (FR-33, P31) | «restic %1 is too old; Kestic needs at least %2» / «restic not found; at least %1 required» | “restic source” setting (`check_restic_source`) |
| Password store locked | blocking | «Der Passwortspeicher (KWallet) ist gesperrt. Kestic kann nicht auf die Ziele zugreifen.» (AC-M6-11-3) | «The password store (KWallet) is locked. Kestic cannot access the destinations.» (AC-M6-11-3) | “Unlock…” triggers the Secret Service unlock prompt; afterwards the action continues without restart |
| Server certificate untrusted (`x509: certificate signed by unknown authority`) | `Error` | «Dem Zertifikat des Servers wird nicht vertraut. Installieren Sie die Zertifizierungsstelle des Servers im System.» (AC-M6-11-4) | «The server’s certificate is not trusted. Install the server’s certificate authority in the system.» (AC-M6-11-4) | Help action (“Help” → manual chapter “Own server with own certificate”, AC-M6-13-5 (c)) |
| Destination only allows appending (append-only: `forget`/`prune` with HTTP 403 / refusal) | `Warning` | «Das Ziel erlaubt nur Anhängen. Die Aufbewahrung kann hier keine alten Snapshots entfernen.» (`append_only`) | «The destination only allows appending. Retention cannot remove old snapshots here.» (`append_only`) | – |
| Snapshot missing at destination (`no matching ID found` / `failed to load snapshot …`) | `Error` | «Der Snapshot existiert am Ziel nicht mehr» (`snapshot_missing`) | «The snapshot no longer exists at the destination» (`snapshot_missing`) | – |

## Read-Only Mounting (`restic mount`, #552)

- **Invocation:** `restic mount <mount_point>` with default shared lock (no `--no-lock`, except `--no-lock` when `read_only = true`), password via `RESTIC_PASSWORD_COMMAND` or protected backend environment (NFR-02).
- **Mount point:** User-private directory `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>` with permissions `0700` (no `/tmp` fallback).
- **Unmounting:** `SIGINT`/`SIGTERM` to `restic mount` with `fusermount -u` fallback (and `-uz` on daemon shutdown); afterwards the empty directory is removed (also on daemon shutdown / logout as well as for orphaned empty directories on daemon startup).

# AGENTS.md – Kestic

Entry point for all agents (Claude Code, Antigravity, etc.). Read this first, then load only the parts of the specification needed for the current story.

## Goal

Kestic is a native KDE Plasma desktop app that makes restic backups easy for end users while still allowing full restic configuration ("As simple as Déjà Dup, as powerful as restic"). Stack: Rust + CXX-Qt + Kirigami (QML). License: `GPL-3.0-or-later`, REUSE 3.0.

**Guiding principle:** Kestic makes restic simple for everyday users. It hides nothing — every value for troubleshooting or the shell path is reachable. Advanced users get a documented shell path instead of exotic GUI options, and ways out of an error always stay inside Kestic, never "run restic by hand".

## Spec – What to Load When

| File | Content | Load when … |
| --- | --- | --- |
| [docs/spec/verhalten/index.md](docs/spec/verhalten/index.md) | Overview of feature areas, Definition of Done, AC format | always (briefly) |
| `docs/spec/verhalten/<area>.md` | Acceptance criteria (behavioural contract) by feature area (milestones and stories live on GitHub) | the feature area of the story |
| [docs/spec/glossary.md](docs/spec/glossary.md) | Binding terms UI ↔ code ↔ restic | always (never invent terms) |
| [docs/spec/requirements.md](docs/spec/requirements.md) | FR/NFR with IDs, priorities, specifications | the IDs named by the story |
| [docs/spec/decisions.md](docs/spec/decisions.md), [docs/spec/adr/](docs/spec/adr/) | Decisions and rationales | when a story touches a decision |
| [docs/spec/domain-model.md](docs/spec/domain-model.md) | Destination, Backup, Run, states, config, persistence | `core` stories |
| [docs/spec/architecture.md](docs/spec/architecture.md) | Components, daemon, packaging, secrets, scheduling, tech stack, code structure, threat model | `daemon`, packaging, system stories, module layout |
| [docs/spec/restic-integration.md](docs/spec/restic-integration.md) | restic commands, flags, JSON, exit codes → messages, minimum version | anything that invokes restic |
| [docs/spec/dbus-api.md](docs/spec/dbus-api.md) | Daemon ↔ GUI | D-Bus, GUI stories |
| [docs/spec/ui/index.md](docs/spec/ui/index.md) + [docs/spec/ui/verfassung.md](docs/spec/ui/verfassung.md) + one part from `docs/spec/ui/` | GUI spec (index, constitution `V-01`–`V-08` + part per "Parts" table) | GUI stories |
| [docs/spec/test-strategy.md](docs/spec/test-strategy.md) | Test levels, AC structure, test quality, fixtures, isolation | every story with tests |
| [docs/spec/manual-acceptance.md](docs/spec/manual-acceptance.md) | Checks performed by a human | milestone closing |

Specification language: English. Code, identifiers, and `msgid` are in English; `po/de/kestic.po` uses Standard German with `ß` and `„…“` (U11), and `de_CH` and `de_LI` are generated at build time using `msgfilter` (`ss`, `«…»`, `%1%`).

## Skills – When to Load Which

Project-specific skills live agent-neutrally under [.agents/skills/](.agents/skills/) (also linked under `.gemini/skills/` and `.claude/skills/` via symlinks). Before working on matching stories, read the corresponding `SKILL.md`:

| Skill | File | Load when … |
| --- | --- | --- |
| CXX-Qt & Kirigami | [kestic-cxxqt-kirigami](.agents/skills/kestic-cxxqt-kirigami/SKILL.md) | `gui/`, QML, `QAbstractListModel`, offscreen smoke, accessibility (NFR-09) |
| D-Bus, Daemon & Fakes | [kestic-dbus-and-fakes](.agents/skills/kestic-dbus-and-fakes/SKILL.md) | `daemon/`, `zbus`, tray, notifications, Secret Service, system fakes (UPower/NM/logind/UDisks2) |
| restic Integration | [kestic-restic-integration](.agents/skills/kestic-restic-integration/SKILL.md) | `restic` invocations, JSON parsing, exit codes, SFTP/S3/REST tests, download/PGP, keys |
| i18n | [kestic-i18n](.agents/skills/kestic-i18n/SKILL.md) | new/changed UI strings (`po/de/kestic.po`), `kestic-i18n`, language-independent codes, text lints |
| Public Docs & Site | [kestic-public-docs-and-site](.agents/skills/kestic-public-docs-and-site/SKILL.md) | `site/` (Astro/TS showcase + `F1` handbook), `README.md`, `docs/releases/`, `packaging/screenshots.tsv`, Voice & Text Culture |
| Code Structure & Splits | [kestic-code-structure-and-splits](.agents/skills/kestic-code-structure-and-splits/SKILL.md) | 1,500-line / 150-line splits (NFR-12), feature areas (ADR-0011), sub-`QObject` extraction, `.config/nextest.toml`, smoke splits |
| Milestone Autonomy | [kestic-milestone-autonomy](.agents/skills/kestic-milestone-autonomy/SKILL.md) | a milestone runs largely autonomously on the integration branch `next-release` (daily story work in `SKILL.md`, contract in `story-contract.md`, kickoff/sync/DoD in `milestone-lifecycle.md`) |
| Leitstand | [leitstand](.agents/skills/leitstand/SKILL.md) | a session supervises milestone agents and acts as maintainer on `next-release` (instance template [.devcontainer/leitstand.env.example](.devcontainer/leitstand.env.example), project knowledge under `LEITSTAND_KNOWLEDGE`) |

## Workflow

1. **Choose story:** Pick an issue from the current GitHub milestone (order/dependencies in the issue, behavioural contract in `docs/spec/verhalten/`).
2. **Research & inner loop:** When multiple spec/code dependencies exist, first extract a compact AC/UI/glossary checklist using read-only research subagents. Parallelize independent subtasks (`core` / `daemon` / `gui`, separate test files) in the **shared checkout** (never two concurrent write accesses to the same file). Test targetedly in the inner loop (`cargo test -p …`, `clippy`, affected smoke scenes); wait reactively for background tasks/subagents instead of polling.
3. **Tests first:** Read ACs (record new/changed ACs in `docs/spec/verhalten/` in the same PR). Every AC (except "Test: manual") has an automated test; Rust tests are written first and fail. Test names/comments name the AC ID; each sub-statement `(a)`, `(b)`, … has its own assertion without `||` fallback and without `let _ =` on measured values ([docs/spec/test-strategy.md](docs/spec/test-strategy.md)).
4. **Implementation:** Per [docs/spec/architecture.md](docs/spec/architecture.md) §Code Structure (`core/src/<module>.rs` or `core/src/<area>/<module>.rs`, unit tests in `<module>/tests.rs`, `daemon/src/service/…`, `gui/src/<area>/…` with a dedicated QML file instead of `Main.qml`); keep GUI thin, logic in `core`.
5. **GUI wrap-up:** Visually inspect offscreen screenshots under `target/smoke-artifacts/`; update new UI strings in `po/de/kestic.po`.
6. **Verification:** `just verify` must be green. Do not check off manual ACs yourself; leave them open in [docs/spec/manual-acceptance.md](docs/spec/manual-acceptance.md).
7. **Milestone closing:** Align English [README.md](README.md) with the milestone state. The closing PR to `main` creates `docs/releases/<tag>.md` ([docs/releases/README.md](docs/releases/README.md)). Do not change version numbers in `Cargo.toml`; versions come only from Git tags, and only the release workflow creates tags/releases (started by the maintainer; agents cannot start it).

## Verification Command

`just verify` (`scripts/verify-parallel.sh`) covers `cargo fmt --check`, `cargo clippy -D warnings` (including `kestic-gui` with `test-harness`), `cargo nextest` (including verifying that `.deb` contains no test harness), `cargo deny check`, restic integration tests (latest version + 0.18.0 for version-dependent behaviour, [docs/spec/test-strategy.md](docs/spec/test-strategy.md)), QML smoke + offscreen screenshots, `reuse lint`, and size checks.

## Hard Rules

### Test Isolation

Tests never touch real user data or configuration:

- `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR` point to a tempdir.
- Dedicated `dbus-run-session`; never the user's D-Bus session, never the real KWallet.
- Only temp repos and local test servers on random ports (`rest-server`, `rclone serve s3`, user-`sshd`); never real repos.
- SSH only with `-o UserKnownHostsFile=<tempdir-path>`, `-F <test-ssh_config>`, `-o IdentitiesOnly=yes` (OpenSSH resolves `~` via `/etc/passwd`, not via `$HOME`).
- Do not assume or write anything under `/etc/xdg/autostart`; never create real autostart or systemd entries.
- Tests do not run as root.

### Test Quality

- One test function per AC or per story (no catch-all tests across multiple stories); each sub-statement `(a)`, `(b)`, ... of an AC gets its own assertion.
- No assertion with `||` as fallback, no `let _ =` on measured values; every test must fail if the feature is removed ([docs/spec/test-strategy.md](docs/spec/test-strategy.md)).

### Time Source (P36)

No direct system clock queries (`SystemTime::now()`, `OffsetDateTime::now_utc()`, etc.) in `core` or `daemon`; all time-dependent logic uses the `Clock` trait from `core/src/clock.rs`.

### Warnings & Lints (NFR-12)

Every warning in Rust (`clippy -D warnings`), C++ (`build.rs`), QML (`stderr` in offscreen smoke), gettext/PO, or `reuse lint` that can be cleanly fixed must be fixed at the root cause (refactoring/parameter structs, removing dead code, including third-party/system headers via `-isystem`). No warning suppressions (`#[allow(...)]`, `#![allow(...)]`, `#pragma`, `#[ignore]`, etc.) as a shortcut — exceptions only locally for immutable external protocol signatures (e.g. `org.freedesktop.Notifications.Notify`) or Cargo test helper modules (`tests/common/mod.rs`), never module-/crate-wide in production code.

Additionally, the size limits from [docs/spec/architecture.md](docs/spec/architecture.md) §Code Structure apply without exception: `too_many_lines` (threshold 150 lines in `clippy.toml`) and a maximum of 1500 lines per `.rs`, `.qml`, and `.cpp` file under `src/` and `tests/` (excluding generated code; target corridor 400–1000 lines for test files, and new/renamed test files use domain names instead of `m<N>_` prefixes), enforced by `just verify`.

### Stack & Tooling Guardrails (from M0)

- **Workspace boundaries:** Call file-reading tools (`view_file`) only inside the repo; when needed, inspect system QML (`/usr/lib/...`) or `~/.cargo/...` via the shell (`run_command`) or load the matching skill.
- **Environment:** If `cargo`/`just` are missing in a non-interactive shell, add `~/.cargo/bin` to `PATH`; `rust-version` in `Cargo.toml` matches the toolchain in `rust-toolchain.toml` (Renovate bumps both together) and also applies to `clippy`.
- **Dependency updates:** They arrive as PRs from Renovate (`.github/renovate.json`, overview in issue "Dependency Dashboard"); `just verify` decides whether a combination fits. Renovate merges patch, digest, lockfile, and minor updates from 1.x upwards itself after green required checks; majors, `0.x` minors, as well as restic, rest-server, and rclone never (typescript stays below 7). restic 0.18.0 remains the minimum version in `scripts/bootstrap.sh`.
- **i18n tests:** `glibc` ignores `LANGUAGE` when `LANG=C.UTF-8` → run tests with `LANG=en_US.UTF-8` and `LANGUAGE=de|en`.

### Stop & Ask

Do **not** decide on your own for these points:

- changing the spec (including acceptance criteria),
- adding a new dependency (crate, system package, tool),
- introducing a second pipeline, second parser/renderer, or second generator for an already solved task (see "Single Pipeline"),
- license-relevant crates,
- destructive operations against repos that are not temp repos.

Mechanics: In a milestone run via GitHub issues ([kestic-milestone-autonomy](.agents/skills/kestic-milestone-autonomy/SKILL.md)), post the question as a comment on the story's issue (naming options and recommendation), set the `needs-maintainer` label, and continue with the next independent story; in interactive mode, ask directly.

### Single Pipeline (1 Tool per Task)

The same task (e.g. Markdown → HTML, link/anchor resolution, validation, quoting, or artifact generation) is **never** rebuilt in two languages or two parallel pipelines. The leading tool owns the pipeline (e.g. `site/` with Astro & TypeScript for the online and offline handbook, without `.js` files under `site/src/` and without a second Markdown renderer in Rust). Before introducing a second pipeline or a second parser/renderer: **Stop & Ask**.

### Voice & Text Culture

Public texts ([README.md](README.md), `site/`, `docs/releases/`, UI texts, and error messages):

- **Positive and calm:** describe what Kestic *does* and *supports* — no defensive negative lists ("what doesn't work", unless it is a genuine limitation/security boundary).
- **No comparisons with third-party projects:** never mention other backup tools or desktop apps as a contrast or benchmark.
- **Everyday language without jargon:** understandable terms instead of internal abbreviations or buzzwords (e.g. no `MVP`, `secret-free`, `zero-knowledge`).
- **Honest privacy notes:** clearly distinguish between secrets (passwords/tokens stay in the password store) and visible metadata such as paths or hostnames (e.g. in logs or diagnostic exports).

### Secrets

Never put secrets in argv, logs, config, or test output. Repo password only via `RESTIC_PASSWORD_COMMAND` → `kestic secret get <destination-id>`; backend credentials only via child-process environment (NFR-02).

### Terminology

Use only terms from [docs/spec/glossary.md](docs/spec/glossary.md). Do not use: "Profil", "Job", "Ignore", "Advanced-Modus" (or "Profile", "Job", "Ignore" as rule/file/list, "Advanced mode").

### Comments

Comments explain what code does, and at most why. No references to decisions, variants ("Option A+"), dates, acceptances, or review rounds; provenance belongs in the commit message, PR, and spec. Spec IDs (story, AC, FR/NFR, P-numbers) in production code only where they would be the sole explanation; otherwise spell out the why instead. In tests, AC IDs remain mandatory.

### License

Every new file must carry an SPDX header according to the license rule in [docs/spec/decisions.md](docs/spec/decisions.md); `reuse lint` must be green.

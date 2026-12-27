# Architecture

Domain model and persistence: [domain-model.md](domain-model.md). D-Bus interface: [dbus-api.md](dbus-api.md). restic facts: [restic-integration.md](restic-integration.md). Decisions: [decisions.md](decisions.md).

## Components and Execution

```
┌──────────────────┐  D-Bus   ┌──────────────────────────────┐  spawn + JSON  ┌────────┐
│ gui              │◄────────►│ daemon (XDG autostart)       │───────────────►│ restic │
│ CXX-Qt + Kirigami│          │ scheduler, queues,           │                └────────┘
└────────┬─────────┘          │ tray (ksni), notifications,  │
         │                    │ UPower/NM/logind signals     │
         │                    └──────────────┬───────────────┘
         │      ┌──────────────────────┐     │
         └─────►│ core (pure Rust)     │◄────┘   Model, config (TOML/serde), restic runner,
                │                      │         JSON parser, secrets, scheduler,
                └──────────────────────┘         source/condition checks
                           ▲
         `kestic secret get <destination-id>`  ◄── RESTIC_PASSWORD_COMMAND / expert mode
```

- **Binaries:** one binary `kestic` with subcommands `kestic` (GUI), `kestic daemon`, `kestic secret get`; `.desktop` for GUI, autostart entry for daemon (F19). In MVP, the daemon also loads Qt (E17, FR-52).
- **Daemon = sole executor and state owner.** Starts with the session via `/etc/xdg/autostart/<app-id>.daemon.desktop` from the package (like Déjà Dup; an entry in `~/.config/autostart` would remain orphaned after `apt remove`) with `Exec=kestic daemon --autostart` and `TryExec=/usr/bin/kestic` (E11, P34). The daemon thus starts for every user: **with `--autostart` and without Kestic configuration, it exits immediately** (no tray, NFR-11 preserved). Started by the GUI (without `--autostart`), it stays running and accepts the initial configuration (onboarding, F14). Can be disabled per user in System Settings under "Autostart" (XDG override with `Hidden=true` **[assumed, Plasma KCM toggle not yet manually verified separately]**). App ID in reverse-DNS format of an own domain: `net.daester.Kestic` (`org.kde.*` only for official KDE projects).
- **After `apt remove`:** Files under `/etc` are conffiles and remain until `purge` **[verified: M0-S05, M1-S17 (dpkg standard)]** → autostart entry present after `remove`, but inactive thanks to `TryExec`; removed after `purge` (P34).
- **Package update:** dpkg replaces the binary via `rename`, the old inode stays open → the daemon checks `/proc/self/exe` for "(deleted)" and compares inodes `(st_dev, st_ino)` without an extra `inotify` dependency; automatic restart waits until the running run finishes (E11).
- **Daemon ↔ GUI (F14):** Only the daemon writes config and state; the GUI modifies via D-Bus calls (`core` validates). Bus name acts as single-instance lock (autostart + GUI do not start a second daemon). Interface versioned (`net.daester.Kestic1`), separate artifact [dbus-api.md](dbus-api.md). The GUI reports `WindowActive(bool, page)` (U17) to the daemon so it can show notices in the window instead of duplicating them; system notifications remain per F3.
- **Termination via `SIGTERM` (M6-S36):** On logout, systemd terminates the daemon (`app-…@autostart.service`) with `SIGTERM`. The daemon catches the signal via `signal-hook` (without a custom `unsafe` handler; `SIGINT` and `SIGHUP` remain unchanged): from that signal onward, no new restic starts (neither queue, schedule, nor D-Bus call), every running restic process receives `SIGTERM` and releases its lock. The daemon waits at most 10 s from the signal, shared across all processes; afterwards, remaining processes and their descendants receive `SIGKILL` (their lock stays behind as after a crash). It writes every running or waiting run as `interrupted` to history without counting the slot as completed, releases the bus name and single-instance lock, and does not restart a replaced binary. `ConfirmQuit` remains as before.
- **[verified: reference system]** Plasma uses `systemd-xdg-autostart-generator`: XDG autostart entries run as `app-…@autostart.service`.
- **Dedicated scheduler in the daemon:** computes due runs from schedule + last successful run. **Catch-up:** on daemon start and after waking from suspend (logind signal `PrepareForSleep`), overdue runs are started provided run conditions are met. If the snapshot of the last success is missing in the destination (AC-M6-42-1), the backup is due and the scheduler calculates from the newest still-existing snapshot instead of the last run. The clock is injectable (Clock trait in `core` from M1 so M5 does not depend on M3; P36, AC-M1-18-1).
- **GUI starts the daemon when needed** (e.g. after a crash or disabled autostart) and shows when it is not running. Without a running daemon there are no scheduled runs → monitoring warning (FR-12).
- **Tray = visible face of the daemon** (same process, `ksni`): status, progress (percentage, processed bytes, estimated remaining time from `backup --json` status messages, P5), next run, "Back up now", "Pause", "Cancel running backup" (FR-21), "Open Kestic", "Restore files…", (AC-M4-05-24), "Create kit…" (AC-M6-10-1), "Update restic…" (post-MVP, FR-51), "Quit Kestic…" (NFR-11). **SNI status (K1 = B):** Tray entry always registered as long as the daemon runs; status and overlay per overall state per table in [ui/tray-und-benachrichtigungen.md](ui/tray-und-benachrichtigungen.md) §10.1: `NeedsAttention` on blocking state, error, overdue; `Active` on warning, run, pause; otherwise `Passive` (including waiting, interrupted, never run); Plasma shows `Passive` in the expanded area **[verified: reference system Plasma 6.6.6]**.
- **Notifications:** The daemon sends via `org.freedesktop.Notifications` (`notify-rust`); Plasma displays them in the notification area and its history. Because the daemon keeps running, it can react to actions ("Details" opens the GUI at the run, "Retry").
- **Benefit:** same mechanism natively and in Flatpak (Background portal), without systemd timers; run conditions and signals in one place.

## Packaging

| | Native (`.deb`, MVP) | Flatpak (Phase 2) |
| --- | --- | --- |
| restic | System restic ≥ 0.18.0 or app-managed (FR-33) | bundled |
| Autostart daemon | XDG autostart (`/etc/xdg/autostart/`, E11) | Background portal (`RequestBackground` with `autostart`); KDE portal implements `Background` **[verified: reference system]** |
| File access | full (user) | `--filesystem=home` or `host` |
| Secrets | Secret Service (KWallet) via Rust crate | see this document |
| `restic mount` (FUSE) | possible | problematic → browsing via `ls --json` |
| Root/system backup | out of scope | out of scope |

- Native development is simpler (no sandbox), Flatpak distribution is simpler (one package for all distros); command display (FR-34) is packaging-dependent.
- **`gpgv` is a `Depends` of the `.deb`** (in `gui/Cargo.toml`, `[package.metadata.deb]`). Kestic uses it to verify the signature of app-managed restic (FR-33, "restic Provisioning") and does not look for a substitute at runtime. `ssh` and `rclone` are not dependencies; if missing, the destination type shows "needs installation". The `.deb` lists them under `Suggests: rclone, openssh-client` (Debian Policy 7.2: make Kestic more useful, most installations do not need them), never under `Depends` or `Recommends`.
- **Building the `.deb` only via `just deb`:** It sets `--remap-path-prefix` (Rust) and `-ffile-prefix-map` (C++) so `/usr/bin/kestic` contains no build-machine paths (NFR-01); a direct `cargo deb` does not do that. Likewise, `just deb` builds the offline handbook from `site/` via Astro (`site/astro.offline.config.ts`) into `/usr/share/doc/kestic/html/` (single handbook pipeline, see [§Showcase Site](#showcase-site-github-pages)). Dev fallbacks for icons and translations from the source tree exist only in debug and `test-harness` builds.
- **Build stamp in journal:** The daemon's startup line states the version (from Git tags, §Release) and Git revision of the build (`kestic-daemon 0.4.0 (a561018[-dirty]): started (pid …)`), determined by `daemon/build.rs` via `kestic-build-stamp` and `git`; without `git` or outside a checkout the revision is `unknown`. After a package update (M3-S11), before and after differ only in this stamp (AC-M3-11-4).
- **Signed APT repository (`#276`):** The `.deb` installs the public Ed25519 package-signing key `/usr/share/keyrings/kestic-archive-keyring.gpg` (generated from `packaging/apt/kestic-archive-keyring.asc`) and optionally configures `/etc/apt/sources.list.d/kestic.sources` in deb822 format for `https://swissbite.github.io/kestic/apt` (`stable`/`main`/`amd64`) via `debconf` (`Depends: debconf (>= 0.5) | debconf-2.0`; `config`, `templates`, `postinst`, `postrm`) (opt-out as well as manually edited or deleted files are respected per Debian Policy 10.7.3; `postrm purge` only removes a Kestic-managed file). Updates come solely via `apt` or KDE Discover; Kestic does not poll in the background for its own app updates.

## Native Packages

**[verified: reference system]** Reference system TUXEDO OS 24.04.5 (Ubuntu base noble): Plasma 6.6.6, KDE Frameworks 6.24.0, Kirigami 6.24.0 (`qml6-module-org-kde-kirigami`), Qt 6.10.2. The restic from Ubuntu 24.04 package sources is 0.16.4 (too old, FR-33).

- A `.deb` built on the reference system TUXEDO OS requires Qt ≥ 6.10 and KF ≥ 6.24.
  - Libraries: dependencies computed by `dpkg-shlibdeps`; `libqt6core6t64` and `libqt6qml6 (>= 6.10)` are additionally listed manually in `Depends`. QML is compiled to bytecode only (`qmlcachegen --only-bytecode`), because AOT-compiled C++ uses private Qt symbols and ties the `.deb` to the exact Qt patch version.
  - QML modules (Kirigami, QtQuick) are loaded only at runtime → **manually** as `Depends` with minimum version, e.g. `qml6-module-org-kde-kirigami (>= 6.24)`, `qml6-module-org-kde-kirigamiaddons-datetime (>= 1.11)`, `qml6-module-org-kde-kirigamiaddons-tableview (>= 1.11)` (per [ui/index.md](ui/index.md), approved; version 1.11.0 verified only on the reference system TUXEDO OS, not checked for Ubuntu 26.04 and KDE neon).
- `Recommends: restic (>= 0.18.0)`. **[verified: reference system, test package with `apt-get -s install`]** apt lists restic under "Recommended packages", does not install it, and still installs the package.
- **Compatible systems** (per packages.ubuntu.com / packages.debian.org / release news):

| System | Plasma / KF / Qt | fits |
| --- | --- | --- |
| TUXEDO OS 24.04 | 6.6.6 / 6.24 / 6.10.2 | ✅ Reference |
| Ubuntu/Kubuntu 26.04 | 6.6.4 / 6.24 / 6.10.2 | ✅ |
| KDE neon (Ubuntu 24.04 base) | 6.8.1 / 6.31 / Qt 6 minor not checked | ✅ expected |
| Debian 13 | 6.3.6 / 6.13 / 6.8.2 | ❌ |
| Kubuntu 24.04 | 5.27.11 (Plasma 5) | ❌ |

- Minimum base = TUXEDO. Broader base only by building on the oldest target system (container).
- Other package formats (rpm, AUR) not in MVP.

## Release

Decisions from 2026-11-22 ([decisions.md](decisions.md), Q7) as well as the switch to thematic milestones after `v0.7.0`. One release per milestone or batch (`v0.4.0` after M4, `v0.5.0` after M5, `v0.6.0` after M6, `v0.7.0` after M7; `v1.0.0` will be set later by the maintainer, Decision 2026-11-26). In between, a pre-release is published on every merge into the neutral integration branch `next-release` (formerly `m<n>`).

- **Release kind (Decision 2026-11-26, #224):** A tag `v<major>.<minor>.<patch>` without a suffix (`v0.6.0`, later `v1.x`) is a normal GitHub release marked «Latest». Only branch builds (`v<major>.<minor>.<patch>-next.<k>` on `next-release`, or historically `v0.<n>.0-m<n>.<k>`) and `-rc.<k>` (release candidates) are pre-releases and never «Latest». The workflow derives `prerelease` from the tag suffix and sets `make_latest` only for normal releases; dry run shows the planned flags (AC-M6-16-1 to -16-4).

- **Version only from Git tags:** No commit changes a version number. `Cargo.toml` stays fixed at `0.0.0`, all crates have `publish = false`. The crate `kestic-build-stamp` (`build-stamp/`) determines the version at build time: `KESTIC_VERSION` if set (the release workflow sets it from the tag), otherwise `git describe --tags --match 'v*'` in Debian form (`v0.4.0` → `0.4.0`, `v0.4.0-m4.3` → `0.4.0~m4.3`, two commits later `0.4.0~m4.3+2.g<hash>`), otherwise `0.0.0~dev+g<hash>` or outside a checkout `0.0.0~dev`. `~` sorts a pre-release before its release, so `0.4.0` replaces every `0.4.0~m4.<k>` in apt. The daemon (`build.rs`) embeds it as `KESTIC_VERSION` into the binary; journal startup line, tray line, and "About Kestic" display it. `just deb` fetches it via the `kestic-build-stamp` binary and passes it with revision `-1` to `cargo deb --deb-version`.
- **Release:** started only by the maintainer, in GitHub under Actions → "Release" → "Run workflow" on `main`, choosing `major`, `minor`, `patch`, `premajor`, `preminor`, `prepatch`, or `prerelease` (meaning as in npm's `semver inc`; the `pre…` levels produce release candidates `-rc.<n>`). The next version follows the highest `v*` tag on `main`, including pre-releases of integration branches: after `v0.4.0-m4.12`, `minor` yields `v0.4.0`. For this, the integration branch `next-release` (formerly `m<n>`) is merged into `main` with a merge commit (no squash, no rebase), otherwise its tags are not on `main`; dry run shows the calculated version beforehand. A release needs the highlights `docs/releases/<tag>.md` (format in [../releases/README.md](../releases/README.md)), which the milestone agent creates in the closing PR; a release candidate uses its version's highlights if present. The workflow waits for the green Verify run of the commit on `main` (aborts if it does not appear within 5 minutes; otherwise at most 90 minutes), builds the `.deb` in the CI image via `just deb` (same steps as the `release` job in `verify.yml`), only then creates the tag via the API (without a commit), and publishes the release. Agents cannot start it: the agents' GitHub App only has `actions: read`.
- **Pre-release per merge:** Every push to `next-release` builds the `.deb` and publishes `v<next-patch>-next.<k>` (Debian version `<next-patch>~next.<k>`), `k` = number of first-parent commits since the newest release tag on `main`; older `m<n>` branches continue publishing `v0.<n>.0-m<n>.<k>` since `m<n>-start`. The notes list the closed issues referenced by the merged PR (`#<n>` in title or body; keywords like "Closes" do not link in PRs targeting branches other than `main`), and the generated PRs since the branch's previous pre-release. No highlights, no screenshots, and no waiting for Verify (the PR was green before merge). Per branch, the newest three pre-releases are kept; older ones are deleted along with their tag.
- **Release notes:** apart from the highlights, zero manual work: highlights, the closed issues of the thematic GitHub milestone(s) named in the highlights with links, the GitHub-generated list of all PRs since the last release without a pre-release suffix (for branch pre-releases, since that branch's previous pre-release), grouped by labels (`.github/release.yml`). There is no `CHANGELOG.md`; the releases are the changelog.
- **Assets:** `.deb`, `SHA256SUMS` (with the filename as GitHub lists the asset: GitHub replaces `~` with `.`, AC-M6-15-1), and a build-provenance attestation of the `.deb` (`actions/attest-build-provenance`), plus on a release the GUI smoke test screenshots from the Verify run (`kestic_<version>_screenshots.zip`) and the AppStream metainfo screenshots individually under their fixed names from `packaging/screenshots.tsv` (AC-M6-23-4); the metainfo in the `.deb` points to these assets of its own release. Full releases (`kind == 'release'`, `latest == 'true'`, not on `dry-run` or pre-releases) additionally attach the signed APT repository `apt-repo.tar.gz` (`pool/`, `Packages*`, DEP-11 `Components-amd64.yml.gz` including 64×64 and 128×128 PNG icons for KDE Discover, `Release`/`InRelease`/`Release.gpg`, and `kestic-archive-keyring.gpg`) as a release asset via the protected environment `apt-release` and `scripts/build-apt-repo.py build`. The release is created as a draft with all files and then published; a re-run adopts its own tag and replaces its draft, never touching a published release.
- **Dry run:** The `dry-run` option (default) runs everything except tag, attestation, and release, even on branches other than `main`, and shows version, release notes, and files in the job summary. Without a Verify run for the commit, it uses the screenshots from the last green run on `main` or continues without screenshots.
- **Tag protection:** A ruleset on `refs/tags/v*` allows creating, modifying, and deleting only for the admin role and the GitHub App "Kestic Release" (only `contents: write`, installed only on this repo). The workflow creates tags and deletes old pre-release tags using a short-lived token of this app (`actions/create-github-app-token`; client ID in Actions variable `RELEASE_APP_CLIENT_ID`, key in Actions secret `RELEASE_APP_PRIVATE_KEY`). The "GitHub Actions" integration itself cannot be a ruleset bypass in a personal account's repo. The agents' app has no bypass.
- **Permissions:** minimal per job; `contents: write` only in job `publish` (tag, release, generated notes, cleanup), `id-token: write` and `attestations: write` only in job `attest`. Apart from the release app's key and the signing secrets in the protected environment `apt-release` (`APT_GPG_PRIVATE_KEY`, `APT_GPG_PASSPHRASE`), the workflow needs no further secrets; concurrency per branch, all releases in one group.

## Showcase Site (GitHub Pages)

Decisions from 2026-11-20 and 2026-12-16 ([decisions.md](decisions.md), `#217`). The multilingual project site lives in `site/` (Astro, TypeScript, pnpm) and is published in English (`/kestic/`), German (`/kestic/de/`), and Swiss German (`/kestic/de-ch/`, derived from `de` at build time) at `https://swissbite.github.io/kestic/`.

- **Tooling:** Versions pinned exactly in `site/package.json` and `site/pnpm-lock.yaml`; pnpm via `packageManager`, Node via `devEngines.runtime` (pnpm fetches the pinned version itself). `site/pnpm-workspace.yaml` enforces a minimum age for new package versions (`minimumReleaseAge`) and omits the optional image service `sharp`. `astro check` and unit tests (`pnpm test`) run before every build.
- **Multilingual showcase site (`#217`):** A shared template (`site/src/components/ShowcasePage.astro`) pulls all texts type-checked from `site/src/i18n/en.ts` and `de.ts`; `de-ch` is derived automatically at build time (`ß → ss`, `„…“` → `«…»`, `%1%`, with optional overrides). All pages carry `<link rel="alternate" hreflang="…">` (`en`, `de`, `de-CH`, `x-default`). Exclusively the English root page contains a small inline script (`site/src/i18n/language-detect.ts`) that, without a saved choice (`localStorage` `kestic-lang`), reads `navigator.languages` (`de-CH`/`de-LI` → `/de-ch/`, other `de*` → `/de/`, otherwise English); a language switcher in the header (and in the online handbook) saves the choice in `localStorage`. Without JavaScript, the site works completely. A build check (`site/src/integrations/site-i18n-verify.ts`) validates all three routes, `hreflang`, root script placement, and backlinks from the handbook.
- **Offline handbook (`#562`, `#389`, `#651`):** `site/src/content/docs/` (English and German under `de/`) is the sole Markdown source: Astro generates from it both the online handbook (`/kestic/docs/`, `/kestic/de/docs/`, as well as automatically derived `/kestic/de-ch/docs/` from `de`, with a same-language link back to the showcase page) and the standalone offline HTML (`site/astro.offline.config.ts`, embedded CSS and classic script from TypeScript without `<script type="module">` or root-relative paths), which sits in the `.deb` for `en`, `de`, and `de-ch` under `/usr/share/doc/kestic/html/`, `/usr/share/doc/kestic/html/de/`, and `/usr/share/doc/kestic/html/de-ch/`; additionally, the translated man page sits under `/usr/share/man/de/man1/kestic.1.gz`.
- **Screenshots:** `site/src/screenshots.ts` lists the displayed images (light and dark) per language (`en`, `de`, `de-ch` using German screenshots until dedicated `de_CH` files exist) with size, caption, and alt text. The integration `site/src/integrations/screenshots.ts` copies exactly these files from `target/smoke-artifacts/` or `KESTIC_SCREENSHOTS_DIR` to `site/public/screenshots/`; if an image is missing in any language or its size does not match, the build fails. Exception for PR builds (`KESTIC_SCREENSHOTS_ALLOW_MISSING=true`): they take the screenshots from `main`, where newly listed images are still missing, and report that only as a warning. The images are never committed.
- **Pipeline:** `.github/workflows/pages.yml` starts after every successful Verify run of a push to `main` (`workflow_run`, only pushes to this repo), downloads its `smoke-artifacts` artifact, builds the site from current `main` (never from a ref in the event payload; if `main` has moved ahead meanwhile, its Verify run triggers another deploy), and publishes it with `actions/deploy-pages`; no `gh-pages` branch. PRs that modify `site/` only build. The site shows the commit of the screenshots as "Development preview". If the artifact of the latest Verify run on `main` has expired (5-day retention), the pipeline takes the screenshot package of the latest release and displays its version and commit (AC-M6-14-5). Pull requests that only change documentation or the site skip the expensive parts of `verify`; the required check `verify` still reports (AC-M6-14-1 to -14-4). The build looks up the latest final release (highest tag `vX.Y.Z` without suffix, i.e. excluding pre-releases `-next.<k>`, `-m<n>.<k>`, and `-rc.<k>`, regardless of which release GitHub marks as "Latest"; AC-M6-16-3) and shows its version with a `.deb` download; without a release, it shows "no release yet" with build-it-yourself instructions. After publishing a release, the release workflow restarts the pipeline on `main` (`workflow_dispatch`). Later ([§Release](#release)), screenshots will also come from the release. After `pnpm build`, `pages.yml` also downloads `apt-repo.tar.gz` from the latest full release, verifies signatures and checksums via `scripts/build-apt-repo.py unpack` (`--verify-key` and `--sha256sums`), and unpacks the signed APT repository atomically under `/apt/` (`https://swissbite.github.io/kestic/apt`).
- **Local:** `just site` (requires a smoke run), `just site-dev`, `just site-preview`. For the offline handbook in the `.deb` (`just deb`) and the handbook tests (`pnpm test`), `just verify` also uses the pnpm/Node toolchain pinned in `site/`.

## Agent Container (Development)

For largely autonomous work by a coding agent (under `.devcontainer/agents/`: `claude` for Claude Code as default and `antigravity` for Antigravity CLI `agy`), `.devcontainer/` provides a rootless Podman container based on the CI image: dev container definition (`devcontainer.json`, `Containerfile`) and the launch script `.devcontainer/kestic-agent.sh`, which works without `devcontainer` CLI. The repo is cloned inside the container, never bind-mounted from the host; GitHub access only via short-lived installation tokens of the GitHub App `kestic-agent` in `/run/kestic-agent-token/gh-token` (`tmpfs`, `0400`, without administration and workflows; the private key stays on the host); no access to the host's home folder, keyring, D-Bus, or SSH agent. Outbound HTTPS only to the shared allowlist (`.devcontainer/allowed-domains.txt`: GitHub, crates.io, rustup, PGP keyservers, rclone, etc.) plus the chosen backend's allowlist (`.devcontainer/agents/<backend>/allowed-domains.txt`, e.g. Anthropic or Google/Antigravity) via dnsmasq and nftables. The agent runs as `kesticci` without capabilities, receives its assignment from a GitHub issue, and delivers a PR; merges to `main` are rejected by the container (safeguard against mistakes; the ruleset on `main` is binding), a human performs those. Details, boundaries, and usage: `.devcontainer/README.md`.

## Secrets

- **Secret Service API** (`org.freedesktop.secrets`) via the direct client `SecretServiceStore` (`daemon/src/secrets.rs`) based on `zbus 6.3.0` (instead of `secret-service`/`keyring`, cf. [ADR 0001](adr/0001-tech-stack-rust-cxx-qt-kirigami.md)) → on Plasma KWallet, on GNOME GNOME Keyring.
- Per destination: everyday repo password + backend credentials (REST password, S3 access key and secret key, environment variables marked "Secret" in the generic form). The recovery passphrase (FR-35) is **not** stored.
- SFTP authenticates only with a passphrase-less SSH key or via ssh-agent (`BatchMode=yes`); Kestic does not store an SSH passphrase (post-MVP, [milestones/nach-mvp.md](milestones/nach-mvp.md)).
- Passing to restic: NFR-02.
- **[verified: reference system]** KWallet provides `org.freedesktop.secrets`; with PAM unlocking (`libpam-kwallet5`), the wallet is open after login, and autostart services run in the session and reach KWallet. `secret-tool` (`libsecret-tools`) is not a prerequisite.
- Without PAM unlocking, `SecretServiceStore` detects locked collections (`LockedOrPromptRequired`) and triggers interactive unlocking (`unlock_interactive()`) via `org.freedesktop.Secret.Prompt` **[verified: D-Bus fake (`daemon/tests/it/keys/secret_service_and_passwords.rs`) + live unlock on TUXEDO OS; isolated PAM-free session not automated, see [test-strategy.md](test-strategy.md) §Limits of Automation]** → app detects and reports this (AC-M1-13-5).
- Threat model: see section "Threat Model" (F18).

**Flatpak (Phase 2):**

- **[verified: reference system]** The Secret portal implements KWallet (`kwallet.portal` from package `kwallet6`; `kde-portals.conf`: `org.freedesktop.impl.portal.Secret=kwallet`), since KDE Frameworks 6.2 ([KDE Bug 466197](https://bugs.kde.org/show_bug.cgi?id=466197)).
- The portal gives each app its own secret ([portal docs](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Secret.html)); whether libsecret maintains an encrypted file in the app folder or where libsecret stores secrets in Flatpak: **[unverified, check in Phase 2]**.
- A restic path from the sandbox (`/app/bin/restic`) is invalid on the host; a host `secret-tool` cannot find secrets in the app folder → FR-34 uses the app helper `flatpak run --command=kestic <app-id> secret get …`.

## Scheduling, Run Conditions, and Error Handling

- **[verified: reference system]** Plasma 6.6 runs as systemd user units (`plasma-plasmashell.service`), `Linger=no` → session-bound services run precisely when a session exists.
- KDE has no built-in application scheduler; KCron (KCM "Task Scheduler", maintained, Qt 6) edits crontab. Kestic schedules itself in the daemon (this document).
- **Autostart daemon instead of systemd timers:** Trade-off (visibility, quitting, notifications, progress, run conditions, catch-up after suspend, skipped `Condition…=` starts, Flatpak, resources) in [ADR 0003](adr/0003-daemon-mit-xdg-autostart.md).
- **[verified: reference system]** NetworkManager reports `Metered` (global and per device), device type, and `Connectivity` over D-Bus; UPower reports `OnBattery`.
- "Metered" in NetworkManager is an estimate, e.g. by device type and DHCP option `ANDROID_METERED` ([NM docs](https://networkmanager.dev/docs/api/latest/nm-dbus-types.html)); `connection.metered` can be set manually per connection. Whether an iPhone hotspot is detected is unverified → the robust option is "only on network X".
- **Destination unreachable – detection (P32):** Pre-check before every run per backend: Local/Drive = path present (F10); REST/S3/Cloud = TCP connect + HTTP response with 10 s connect timeout; SFTP = `restic cat config` with `ConnectTimeout=10` in `sftp.args` and Kestic timeout 15 s (pure SFTP servers do not allow shell commands); remaining backends (B2, Azure, GCS, Swift, rclone) = `restic cat config` with Kestic timeout 15 s. The restic invocation of the connection test (`TestDestinationConnection`), the check of `AddDestination` and `UpdateDestination` in `"connect"` mode (`cat config`, not `init`), and the password check of `UpdateDestinationPassword` (same `cat config`, for every destination type) also ends after at most 15 s or immediately on a clear error that restic would otherwise retry for minutes; the test then reports "Server not responding" (`not_responding`) with action "Check address and test again". If it fails → `pending` (reason "Destination unreachable"), restic is not started. Exit 1 of a running restic is classified by message: unreachable / DNS / auth / other (table in `restic-integration.md`). Stopped server → status within 15 s. If the pre-check succeeds and restic subsequently aborts with a connection error, the run counts as a transient error (F2: `pending` + backoff). After a successful pre-check, restic may retry backend errors internally for longer **[assumed]**; Kestic sets no runtime timeout, the user can cancel (FR-21).
- **Schedule anchor (AC-M3-01-8):** A new or changed schedule (backup, clean up, verify) counts from the time of the change: slots before it are not caught up, and a backup's overdue count restarts. Clean up and verify each have their own anchor; an unchanged schedule keeps its anchor. A slot is due after the later of last run and anchor, without either one after registration. Persistence in `history.db`: for backups the anchor `backup_state.baseline_at_unix`, for destinations `destination_state.prune_schedule_set_at_unix` and `check_schedule_set_at_unix`. Saving a schedule identical to the previous one changes nothing.
- **Retry after error (F2):** Transient errors (network, destination unreachable, lock/Exit 11): backoff 5 / 15 / 60 min (counted from the end of the last attempt), then next regular slot; alert only when "overdue". Exit 11 during `backup` itself → `pending` + backoff; Exit 11 during the subsequent `forget` → run `Warning` + "forget pending" (F4). Permanent errors (Exit 12 wrong password, Exit 10 repository missing, rejected backend authentication, and unknown or changed SFTP host key, AC-M5-01-4, AC-M5-01-7): immediate alert, no retry, scheduled runs blocked until a run of the backup finishes without such an error again (e.g. after "Update saved password…" and "Back up now"). Other errors (e.g. disk full, unknown exit codes): immediate alert, no retry for the due slot, next regular slot runs normally. `--retry-lock` is deliberately **not** set; Kestic retries itself so status and backoff remain visible **[verified: restic default "no retries"]** (P33).
- **Sleep / lid closed (F9):** **[verified: reference system]** `systemd-inhibit`: `delay` mode exists only for `sleep` and `shutdown`, delays at most `InhibitDelayMaxSec` (default 5 s); logind default `LidSwitchIgnoreInhibited=yes` → closing the lid sleeps despite an inhibitor. During a run, Kestic sets: (1) **inhibit via Desktop Portal** (`org.freedesktop.portal.Inhibit`, flags Idle + Suspend; KDE portal implements `Inhibit` **[verified: reference system]**) against automatic sleep on inactivity, visible in Plasma; (2) logind `sleep` inhibitor in `delay` mode to cleanly stop restic on lid close → run `interrupted`, after wake-up `pending`. That PowerDevil respects the portal inhibit on inactivity is verified **[verified: M0-S10, AC-M0-10-1; `PortalInhibitGuard` must keep the `zbus::Connection` alive]**.

## Onboarding and Destination Types

Flow FR-38 (5 steps):

1. **Source** – default `$HOME`, change via KDE file dialog (Portal `FileChooser`).
2. **Destination type** – list sorted by "ready" before "needs installation" (runtime detection via available executables; `rclone` is typically not preinstalled):

| Destination type | restic backend | needs locally |
| --- | --- | --- |
| External drive / USB | local | – (removable media detection via UDisks2) |
| Folder / other storage | local | – |
| NAS / server via SSH | sftp | `ssh` |
| REST server (e.g. on the NAS) | rest | – |
| Cloud storage S3-compatible, Backblaze B2, Azure, Google Cloud, Swift | s3, b2, azure, gs, swift | – |
| Cloud services via rclone (Google Drive, OneDrive, Dropbox …) | rclone | `rclone` |

   - For "needs installation": explanation, package name, and command `sudo apt install <package>` to copy; then re-check. An "Open in Discover" button (`appstream://` URL) exists only for packages with an AppStream component; `rclone` and `openssh-client` have none **[verified: reference system, `appstreamcli get`]**, so no button.
   - Detection runs in the daemon because it starts restic: the daemon's `PATH` counts (`ListDestinationTypes`). Packages: `openssh-client` for `ssh`, `rclone` for `rclone`, both without an AppStream component.
   - "External drive" is a local destination (`local`) on removable media. The daemon persists removable metadata detected via UDisks2 (`is_removable`, `fs_uuid`, `drive_label`, `mount_relative_path`) on add/connect/update without bumping `config_version`, follows shifted mountpoints via `fs_uuid` + relative subpath, and refuses to back up when a different filesystem (`fs_uuid` mismatch) is mounted at the path.
   - Not as a separate type: SSHFS mount (SFTP backend directly is simpler), SMB/Windows share (restic advises against CIFS; only as an already mounted folder with a warning). Network locations from Dolphin (`smb://`, `sftp://`) are KIO addresses, not filesystem paths; unusable for restic without `kio-fuse` → restrict file dialog to local paths.
3. **Destination details** – per-type form, connection test, detection "Repo exists" → connect, otherwise `init`.
4. **Password + Recovery kit** (FR-35).
5. **Summary** – schedule, excludes, retention with defaults, size estimate (FR-17) → "Back up now" or "Save, back up later".

## SFTP and Host Keys

- **Known servers:** Kestic maintains its own file `~/.local/share/kestic/known_hosts` (`$XDG_DATA_HOME/kestic/`). ssh reads it together with `~/.ssh/known_hosts` and the system file `/etc/ssh/ssh_known_hosts`; Kestic writes only its own file and never modifies the others. Kestic builds both paths from `$XDG_DATA_HOME` and `$HOME`, never via `~` in ssh (P24).
- **ssh options** in `sftp.args`: `-o UserKnownHostsFile=<kestic-file> <~/.ssh/known_hosts>`, `-o StrictHostKeyChecking=yes` (ssh never writes itself), `-o UpdateHostKeys=no`, `-o BatchMode=yes` (no prompts), `-o ConnectTimeout=10`. restic takes the port from the URL. Paths with spaces are quoted by Kestic for ssh and restic (`-o sftp.args=…` as CSV field). Tests additionally set `-F <test-ssh_config>` and `-o IdentitiesOnly=yes` via the `test-harness` feature (environment variable `KESTIC_TEST_SSH_CONFIG`, [test-strategy.md](test-strategy.md)).
- **Unknown server:** Before first access, Kestic searches for the server with `ssh-keygen -F <name> -f <file>` in each of the three files (one call per file; `<name>` = `host` on port 22, otherwise `[host]:port`). Without an entry, it fetches the keys with `ssh-keyscan -T 10 -p <port> -t ed25519,ecdsa,rsa <host>` and displays the first one in this order with its SHA256 fingerprint (§8.7). After confirmation, the daemon writes this exact key as one line (`[host]:port type key`, on port 22 `host type key`, unhashed) into its own file: new file in the same folder, `fsync`, `rename`, permissions 0600.
- **Changed key:** If any of the three files has a different key of the same type for the host, that is an error (`host_key_changed`) without override; Kestic names the file with the old entry (AC-M5-01-7). The same applies if a file knows the host, but it now presents only keys of other types (like OpenSSH with `StrictHostKeyChecking=yes`). Nothing is written without user confirmation: if all entries for the host are only in Kestic's file and none is `@revoked`, the test reports the new key (the conflicting type, otherwise the preferred one) with both fingerprints; after confirmation (`ReplaceHostKey`), the daemon re-checks the files and, under the same lock, replaces only the lines of this host (per `ssh-keygen -F`, including hashed ones; other names on a shared line remain), using the same atomic write as when adding. `~/.ssh/known_hosts` and the system file are never modified by Kestic; if an entry exists there, it remains an error (M6-S62).
- **Cleanup:** When the last SFTP destination on host and port is removed, Kestic deletes its lines from its own file (AC-M5-01-8).

## restic Provisioning

Applies to initial installation and every update of app-managed restic (FR-33, FR-51, P21, P23); there is only this one path, never `restic self-update`.

- **Source:** Release info from `https://api.github.com/repos/restic/restic/releases/latest` (drafts and pre-releases do not count); assets only via `https://github.com/restic/restic/releases/download/v<v>/…`. Redirects only over HTTPS and only to real subdomains of `githubusercontent.com` (e.g. `objects.githubusercontent.com`, not `evilgithubusercontent.com`); any other host aborts (AC-M5-06-11). Only test builds with `test-trust-anchor` may contact the release mock via `http://127.0.0.1`.
- **Trust anchor:** restic's public signing key is embedded in code as a binary export together with its fingerprint `CF8F 18F2 8445 7597 3F79 D4E1 91A6 868B D3F7 A907`. Kestic writes the key to a temporary keyring file and calls `gpgv --keyring <file> --status-fd 1 SHA256SUMS.asc SHA256SUMS`. Valid is only a `[GNUPG:] VALIDSIG` line whose last field (fingerprint of the primary key; the first field may be a subkey) is exactly this fingerprint; `EXPKEYSIG`, `REVKEYSIG`, or `BADSIG` invalidate the check. Kestic only uses a `gpgv` that only root can modify: first `/usr/bin/gpgv`, otherwise one from `PATH`; a `gpgv` in the user's folder could report any signature as valid. Without such a `gpgv`, the download aborts with a message (AC-M5-06-13).
- **Verification:** SHA-256 of the archive (crate `sha2`) against the asset name's line in `SHA256SUMS`; decompress (crate `bzip2`); `version --json` of the new binary must report the release version and be at least 0.18.0 (AC-M5-06-9).
- **Storage:** `~/.local/share/kestic/restic` (directory 0700). Written to a temporary file in the same directory, verified, set to 0755, `fsync`ed, then `rename`d to the target name. On any error, the old binary remains untouched and the temporary file is deleted.
- **Never during a run:** Downloading and verifying run immediately. Only the `rename` waits until no run and no preview using restic is active (backup, maintenance, restore, metadata, previews, dry runs). A run that wants to start during replacement waits for it. The app binary is deleted only when it is not the active restic source and no run is using it; otherwise Kestic rejects immediately (`InUse`) without waiting.
- **Test builds:** Release URL, embedded key, and fingerprint are replaceable only with the Cargo feature `test-trust-anchor` of `kestic-core` (environment variables `KESTIC_TEST_RELEASE_URL`, `KESTIC_TEST_SIGNING_KEY`, `KESTIC_TEST_SIGNING_FPR`). Integration tests enable it via their dev-dependency; `just deb` never builds with it (AC-M5-06-10).
- **Release check (FR-51, F20, post-MVP):** at most every 7 days (via `Clock`), only when the active source is app-managed restic (including via "Automatic") and "Check weekly for new versions" is enabled. The daemon checks at startup and once daily thereafter whether a check is due. A single fetch of release info; timestamp and seen version live in `history.db` (`app_state`); a failed fetch does not change the timestamp. The daemon reports a newer version only if the "restic updates" notification is enabled: tray entry "Install restic <v>" and notification with the same action ([dbus-api.md](dbus-api.md)). Installed only after click.

## Tech Stack

Decision: [ADR 0001](adr/0001-tech-stack-rust-cxx-qt-kirigami.md).

- **Workspace:** `core` (pure Rust, testable without Qt via `cargo test`) / `pdeathsig` (`kestic-pdeathsig`, `publish = false`, isolated `pre_exec` helper for `PR_SET_PDEATHSIG(SIGTERM)`) / `daemon` (incl. tray, notifications, CLI `kestic secret get`) / `gui` (CXX-Qt + Kirigami QML) / `i18n` (shared texts and codes) / `test-support` (dev-dependency for tests only, never in the package). Thin GUI layer, logic in `core`.
- **Crates (per [ADR 0001](adr/0001-tech-stack-rust-cxx-qt-kirigami.md)):** `notify-rust`, `ksni`, `zbus` (incl. direct `org.freedesktop.secrets` client), `cargo-deb`, `cxx-qt`, `cxx-kde-frameworks` (Git commit in `Cargo.toml`).
- **Reason for choice:** The maintainer reviews Rust more easily than C++; the compiler catches a lot in agentically written code.
- **Dependency updates:** Renovate (`.github/renovate.json`) opens Monday PRs for crates (minor/patch bundled; the CXX-Qt crates and the `cxx-kde-frameworks` commit as one group because `cxx-kde-frameworks` requires a specific CXX-Qt version), toolchain with `rust-version`, tools in `scripts/bootstrap.sh` (except minimum restic version), the base image of the CI image, GitHub Actions, and the showcase site; overview in issue "Dependency Dashboard". There are no pinned version locks except typescript `<7`: `just verify` decides whether a combination fits. Patch, digest, lockfile, and minor updates from 1.x upwards are merged automatically by Renovate after green required checks; majors, `0.x` minors, and restic, rest-server, and rclone are reviewed by a human ([decisions.md](decisions.md), row "Renovate: Automerge").

**Foundations:**

- KDE officially documents "Kirigami with Rust" via **CXX-Qt** (KDAB). Chosen is `cxx-qt` 0.10 (incl. `cxx-qt-lib-extras` for `QApplication` + `org.kde.desktop`). Sources: [Setup Rust](https://develop.kde.org/docs/getting-started/kirigami/setup-rust/), [Rust at KDE](https://develop.kde.org/docs/getting-started/rust/).
- KF6 bindings `cxx-kde-frameworks` (KDE Invent, as a Git dependency on a commit): used for KI18n; bindings for KNotifications, KStatusNotifierItem, Solid, KIO, KConfig are not used / not established. Source: [Rust bindings](https://develop.kde.org/docs/getting-started/rust/rust-bindings/).
- System integration without KF bindings via D-Bus in pure Rust (versions at selection time; current ones in `Cargo.toml` and `Cargo.lock`):

| Purpose | Crate | Version |
| --- | --- | --- |
| Notifications (`org.freedesktop.Notifications`) | `notify-rust` | 4.19.0 |
| Tray icon (StatusNotifierItem) | `ksni` | 0.3.7 |
| Secret Service (`org.freedesktop.secrets`, KWallet, GNOME Keyring) | direct client via `zbus` | 6.3.0 |
| D-Bus general (logind, UPower, NetworkManager, UDisks2, systemd, Portal) | `zbus` | 6.3.0 |
| `.deb` package | `cargo-deb` | 3.8.0 |
| Qt bridge | `cxx-qt` | 0.10.0 |
| Syscalls without `unsafe` (`access(W_OK)`, user's uid on restore) | `rustix` (features `fs`, `process`) | 1.1 |
| `PR_SET_PDEATHSIG(SIGTERM)` on child `pre_exec` (isolated `unsafe` crate `pdeathsig`) | `rustix` (feature `process`) | 1.1 |
| Catch `SIGTERM` in daemon (logout, `kill`) without custom `unsafe` handler | `signal-hook` | 0.4 |

**Packaging pitfalls (`.deb`):** Built against the build system's Qt/KF version → `dpkg-shlibdeps` derives minimum versions from used symbols; the Qt minimum version (6.10) is therefore listed manually in `Depends`; an unsatisfiable `Recommends: package (>= x)` is skipped by apt without error (verified with `apt-get -s install`); App ID in reverse-DNS format of an own domain or `io.github.<owner>.<App>`, `org.kde.*` is reserved for official KDE projects.

## Code Structure

Binding layout for new and split modules across all milestones. Rationale: [ADR 0011](adr/0011-code-nach-fachbereichen.md). Externally stable is only the D-Bus interface ([dbus-api.md](dbus-api.md)); `core`'s API changes with every refactor, `daemon` and `gui` follow suit.

| Kind | Location | Note |
| --- | --- | --- |
| D-Bus method | `daemon/src/service/<module>.rs` or, inside an area, `daemon/src/service/<area>/<module>.rs` + `daemon/src/dbus_server.rs` + `daemon/src/dbus_api.rs` | `service.rs` only as thin entry point or module dispatcher; areas see below |
| Domain logic | `core/src/<module>.rs` or, inside an area, `core/src/<area>/<module>.rs` | in GUI only calls, no business logic; areas see below |
| Shared texts and codes | `i18n/src/` (crate `kestic-i18n`) | only what both daemon and GUI need; rule in [dbus-api.md](dbus-api.md) §Texts and Translations |
| GUI model | `gui/src/<area>/<model>.rs` | one file per model instead of monolithic `models.rs`; exception: the CXX-Qt bridges (`#[cxx_qt::bridge]`) of all models sit in `gui/src/models.rs` because cxx-qt-build 0.10 only picks up Rust files of a QML module from one folder (QTBUG-93443); re-check with a newer cxx-qt |
| Dialog / page | dedicated QML file under `gui/src/<area>/` | not inline in `Main.qml`; every QML file imports `net.daester.kestic`, because without this import QML finds the types of its own module only in the file's own folder |
| Shared test fixture | `test-support/src/<area>.rs` (crate `kestic-test-support`, `publish = false`) | `dev-dependency` only; private session bus, headless keyring, GUI smoke harness, test tools, generated test passwords (`password.rs`), template repos (`repo_template.rs`). No test hooks in production code: tests replace dependencies via constructors and configuration (e.g. `DaemonRunConfig.secret_store`) or via real services on the isolated bus. Test harness in the GUI binary (smoke scenes, synthetic inputs, `--simulate-status`) only with Cargo feature `test-harness`, never in `.deb` |

**Areas:** Modules of the same area live from three files upwards in a folder `<area>/` next to the root `<area>.rs` (no `mod.rs`); single modules remain flat. A new root contains only `mod` lines. Area names come from the [Glossary](glossary.md) and are identical across `core`, daemon, and GUI. An area has a clear boundary; catch-all folders whose name says nothing about the contents (`app`, `misc`, `utils`) do not exist. Thus `state` in the daemon is an area: the state that the daemon holds, caches, and publishes via `StatusChanged` and the tray. Visibility: what only its own file needs is private; what only its area needs is `pub(super)`; what only `core` needs is `pub(crate)`. `pub` is what daemon, GUI, `i18n`, `test-support`, or tests under `core/tests/` need, plus what only unit tests or only one feature configuration need (otherwise the compiler reports dead code). `#![warn(unreachable_pub)]` in `core/src/lib.rs` flags `pub` that does not reach outside its module. Paths: functions and constants are referenced via their imported parent module (`use crate::destination::generic;` → `generic::missing_credentials(…)`), types, traits, and macros are imported by name, variants via their imported enum. A path with more than three segments appears only in `use` lines or where a name would otherwise be ambiguous. Across the entire workspace, including tests, `clippy::absolute_paths` (`[workspace.lints.clippy]`) enforces this with `absolute-paths-max-segments = 3` from `clippy.toml`. Exempted are only paths into crate `cxx` (`absolute-paths-allowed-crates`): `#[cxx::bridge]` emits the types of its signatures as `::cxx::…` with the source span, where no `use` can shorten them.

| Area | Modules in `core/src/<area>/` |
| --- | --- |
| `backup` | `dry_run`, `input`, `progress`, `retention`, `run`, `snapshots`, `source` |
| `destination` | `connect`, `credentials`, `generic`, `input`, `known_hosts`, `local`, `probe`, `probe_classify`, `repo_identity`, `s3`, `setup`, `sftp`, `sftp_probe`, `types`, `update` |
| `excludes` | `cleanup`, `eval`, `form`, `import`, `lint`, `matching`, `rules` |
| `keys` | `files`, `flow`, `flow_ops`, `flow_types`, `list`, `password`, `recovery_kit`, `runner`, `secret_text`, `write_refusal` |
| `model` | `backup`, `destination`, `destination_kind`, `ids` |
| `process` | `bounded_command`, `child_guard`, `child_registry`, `hardening`, `pipe`, `watchdog` |
| `restic` | `classify`, `command`, `command_kinds`, `exec`, `gate`, `install`, `redaction`, `release` |
| `restore` | `mount`, `plan`, `preview`, `target` |
| `retention` | `form`, `policy`, `sim`, `timeline` |
| `run` | `errors`, `history`, `log`, `model` |
| `schedule` | `form`, `scheduler`, `types` |
| `snapshot` | `delete`, `diff`, `find`, `foreign_cleanup`, `list`, `ls`, `presence`, `query_list`, `types` |

| Area | Modules in `daemon/src/service/<area>/` |
| --- | --- |
| `backup` | `finalize`, `previews`, `runner` |
| `destination` | `availability`, `connect`, `host_keys`, `unlock`, `update` |
| `restore` | `mount`, `preview`, `runner`, `snapshot_queries`, `snapshots` |
| `run` | `progress`, `supervision` |
| `state` | `cache`, `claims`, `ephemeral`, `summary` |

In the GUI, the models, texts, and QML files of a page sit in their area's folder; the three-file threshold counts QML files as well. Alongside the areas from the Glossary, the GUI has `window` (main window, header, window dialogs), `wizard` (wizards), `settings` (settings), and `shared` (components used by multiple pages and the rows of list models). The parts of `KesticApp` remain in `gui/src/backend/<module>.rs` because they use private fields and helpers of `backend.rs`; `backend.rs` is therefore not a pure `mod` root. An area with `–` has no root and contains only QML files. The C++ files of the smoke scenes sit in `gui/src/smoke/` next to `smoke.rs`. Every QML file sits in an area of this table.

| Area | Modules in `gui/src/<area>/` |
| --- | --- |
| `backend` | `backups`, `daemon_call`, `destinations`, `diagnostics`, `file_chooser`, `forms`, `handbook`, `previews`, `recovery_kit`, `restic_install`, `restore`, `revisions`, `schedules`, `state`, `system_settings`, `window` |
| `backup` | `backups_model`, `dto_builders`, `retention_texts`, `retention_timeline_view`, `summary_texts` |
| `destination` | `destination_input`, `destinations_model` |
| `overview` | `announcements`, `overall_text` |
| `restore` | `restore_backups_model`, `restore_groups_model`, `restore_preview_model`, `restore_snapshots_model`, `snapshot_browse_model`, `snapshot_diff_model`, `snapshot_query`, `snapshot_search_model` |
| `run` | `run_log_texts`, `run_logs_model`, `run_texts`, `runs_model` |
| `settings` | `restic_install_view`, `restic_section_view` |
| `shared` | `rows` |
| `window` | – |
| `wizard` | – |

**Unit tests** of a module `x.rs` sit in `x/tests.rs` and are included with `#[cfg(test)] mod tests;`, without `#[path]`. A folder `x/` next to `x.rs` containing only `tests.rs` and files included by `x.rs` (such as with `include_bytes!`) is not an area.

**Size limits without exception (NFR-12, enforced by `just verify`):**

- **Function length:** Clippy lint `too_many_lines` with threshold 150 lines in `clippy.toml`.
- **File size:** Maximum 1500 lines per `.rs`, `.qml`, and `.cpp` file under `src/` and `tests/` (excluding generated code; target corridor 400–1000 lines for test files, and new/renamed test files use domain names instead of `m<N>_` prefixes), checked by `just verify`.

## Key Handling

Decision from 2026-11-26 ([decisions.md](decisions.md)). A mistake when changing keys can cost access to the backups. Every flow that calls `key add` or `key remove` (create and renew kit, connect with recovery passphrase, future repo password change, FR-41) therefore obeys five rules; each is tested by a simulated failure at its step (AC-M6-02-10 to -14, dedicated test each for S03, S06, and S10):

1. **Add first, remove second:** Every `key add` precedes every `key remove` in the flow; if `key add` fails, nothing is removed.
2. **Verify new key:** The new key is verified with a real `restic snapshots` before anything is removed.
3. **New password saved:** The new password is in the password store (everyday password) or the user has confirmed the kit as "stored safely" (recovery key) before an old key is removed.
4. **Check key ID before `key remove`:** Immediately beforehand, Kestic reads `restic key list` and compares the ID and its role; the key Kestic is currently using to access the repo is never removed.
5. **Last working key:** At least one key that has demonstrably worked in the same flow always remains.

restic receives new passwords only via `--new-password-file` (P37).

Implementation (Halt #242, maintainer decisions):

- **Identity of a key:** `key list --key-hint <id>` with a password marks `<id>` as `current` if and only if that key opens with the password. Before any `key add`, no key may have the new password (`key list` with it exits with Exit 12). Afterwards, every key that opens with the new password belongs to this flow.
- **Reconciliation after every `key add`:** After every attempt, even a failed or terminated one, Kestic determines what restic stored: new IDs compared to the prior list that open with the new password belong to the flow; duplicates are removed under the same rules; an unrelated new key stays. Only Exit 12 allows another attempt; any other response means "not verifiable".
- **Verification on removal:** `key remove` re-checks in the same invocation: `snapshots` with each remaining key (via `--key-hint`), a fresh `key list` with full 64-hex ID, role (for the old recovery key, `user@host` equal and `created` plausible: delta a multiple of 15 minutes up to 14 hours), never the key of the saved password.
- **Time limits:** `key add` and `key remove` 5 minutes, checks 2 minutes (separate limits instead of the 15 s of connection testing); afterwards SIGTERM to the process group, SIGKILL after 5 s, then reconciliation.
- **Environment:** A step receives exactly one password source (`RESTIC_PASSWORD_COMMAND` or `--password-file`); `RESTIC_PASSWORD*`, `RESTIC_KEY_HINT`, `RESTIC_FROM_*`, `RESTIC_REPOSITORY*`, `RESTIC_CACERT`, and `RESTIC_TLS_CLIENT_CERT` from the caller are stripped.
- **Files:** Password files under `$XDG_RUNTIME_DIR/kestic/pw/` (0700, file 0600, never overwritten, deleted after the step), flow records without secret under `$XDG_RUNTIME_DIR/kestic/key-flows/`. Without a usable `$XDG_RUNTIME_DIR`, no key flow runs. At startup, the daemon first reads the records and then deletes password files belonging to processes no longer running.
- **Memory:** Passphrase and new passwords live in a type without `Debug`/`Display`/`Serialize`/`Clone`, wiped with `zeroize` on drop. The daemon is non-dumpable (`PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`). On an error at any step, all existing keys remain unchanged and Kestic reports what failed ([verhalten/schluessel.md](verhalten/schluessel.md), AC-M6-02-10 to -14).

## Threat Model (F18)

What Kestic protects: confidentiality of backed-up data, secrets (everyday password, recovery passphrase, backend credentials), and access to backups. Encryption itself is performed by restic (client-side, authenticated); Kestic ensures passwords and credentials are not exposed on their way to restic and no operation costs access.

### Attacker Model

- **Other users on the machine:** local accounts without root privileges. They can see arguments of other processes (`/proc/<pid>/cmdline`), but not their environment (`/proc/<pid>/environ`), Secret Service, or files with permissions 0600 / directories with 0700 owned by another user (including `$XDG_RUNTIME_DIR/kestic/pw/` and `mounts/<dest-id>`).
- **Processes of the same user:** any application running under the same account, including a malicious one. It has the same privileges as Kestic.
- **Operator or eavesdropper of the destination or network:** the operator of the REST, SFTP, S3, or cloud destination as well as anyone intercepting or altering network traffic there.
- **Finder or owner of a backup medium:** anyone who finds, steals, or otherwise obtains an external drive holding a repository.

### Boundaries

- **Explicitly accepted:** Processes of the same user can read secrets (Secret Service, `kestic secret get`, `/proc/<pid>/environ` for backend credentials via env, NFR-02). Under the same account there is no boundary Kestic could enforce; Secret Service hands out secrets of an unlocked collection to any process in the session. The recovery passphrase resides in the daemon only during a flow and crosses the session D-Bus once (visible to processes of the same user, e.g. via a D-Bus monitor, and in GUI memory). A backend may still complete writing a terminated `key add` after reconciliation; the late key then appears as "unassigned".
- **Root on the machine:** Anyone with root privileges can read memory, secrets, and data of all users; Kestic does not protect against this.
- **Physical access to an unlocked machine:** Anyone sitting at an unlocked session acts as the user (restore data, read secrets, modify destinations); Kestic does not protect against this. Screen locking and full-disk encryption are outside Kestic's scope.
- **Origin of restic:** Kestic trusts restic's release signing key and the system restic or a custom path chosen by the user.

### Risks and Assessment

Qualitative rating (low, medium, high). Likelihood and impact apply without the countermeasure; residual risk rates what remains with it.

| Risk | Attacker | Likelihood | Impact | Countermeasure | Residual risk |
| --- | --- | --- | --- | --- | --- |
| Kit file with plaintext recovery passphrase is read (F8) | Processes of the same user, other users on the machine, finder of a drive, anyone obtaining the file | medium (file is intentionally exported and stored) | high: access to all backups of the destination | Export notice ("Contains the password in plaintext …"), warning when saving into a backup source (delete copy afterwards), file with permissions 0600 regardless of umask, existing file is not overwritten (AC-M6-03-8), Kestic does not store the passphrase, only the key ID; "Renew kit" removes the old recovery key (FR-35) | medium: storage of the file rests with the user (copies, printouts, media) |
| Export script leaks secrets (F16) | anyone obtaining or reading the script | medium (script is meant to be shared and stored) | high: repo password or backend credentials | Script contains no secrets, prompts for them (`read -s`) or uses placeholders; no `kestic secret get` (FR-24) | low: address, sources, and excludes remain readable |
| Secrets in argv, logs, or config | other users on the machine (argv), anyone receiving logs or config (e.g. in a bug report) | high without countermeasure (argv is readable by all users) | high: repo password or backend credentials | Repo password only via `RESTIC_PASSWORD_COMMAND` → `kestic secret get`, backend credentials only via child-process environment, never in logs or config (NFR-02); new passwords via `--new-password-file` pointing to a 0600 file in `$XDG_RUNTIME_DIR/kestic/`, deleted immediately afterwards (P37) | low: processes of the same user see the environment (accepted, Boundaries) |
| Tampered restic binary on download | Network eavesdropper, compromised download server | medium (download over the network) | high: foreign code with all secrets and data | only from GitHub, `SHA256SUMS` + PGP signature via `gpgv` with embedded key and fingerprint, updates via the same path, atomic replace (FR-33, "restic Provisioning") | low: compromised restic release key (Boundaries) |
| Unknown or changed SFTP server (man-in-the-middle) | Network eavesdropper | low | medium: backups go (encrypted) to a foreign server instead of the destination; SSH key auth does not reveal the key | Confirm fingerprint before first access, changed key without override, `~/.ssh/known_hosts` remains unchanged ("SFTP and Host Keys") | low: user confirms a wrong fingerprint without checking |
| Unencrypted connection to a REST server (`http`) | Network eavesdropper | medium (only if the user enters `http`) | medium: backend credentials readable; contents remain encrypted by restic | "Unencrypted connection" notice in the REST server form | low: user deliberately keeps `http` |
| Environment variables in generic form override Kestic's environment | User themselves or pasted third-party instructions | low | high: wrong repo, foreign password program, or foreign libraries in the restic process | Names like `RESTIC_PASSWORD*`, `RESTIC_REPOSITORY*`, `RESTIC_KEY_HINT`, `PATH`, `HOME`, `LD_*` are rejected by `core` (AC-M5-03-7); inherited credentials and certificates are stripped from restic's environment by Kestic (AC-M5-03-9) | low |
| Found or stolen backup medium | Finder or owner of a backup medium | medium (external drives get lost) | medium: without password only metadata (number and size of repo files, timestamps) | restic encrypts the repository; the password is not on the medium, warning when saving the kit file into a backup source (delete copy afterwards, F8) | medium: weak everyday password can be guessed offline |
| Destination operator reads, modifies, or deletes backups | Destination operator | low (read, modify), medium (outage, delete) | high: loss of backups | restic encrypts and authenticates data client-side; verify (`restic check` without reading data, FR-11) detects missing or inconsistent repo parts, modified contents are rejected by restic on decryption (authenticated encryption); status message when destination is unreachable | medium: Kestic does not prevent or detect deletion, outage, or rollback to an older self-consistent state |
| Loss of access when changing keys | Bug in Kestic, cancellation, or error mid-flow (not an attacker) | low | high: no more access to backups | the five rules of the key write path (AC-M6-02-10 to -14, "Key Handling"): (1) Add first, remove second; (2) Verify new key with `restic snapshots`; (3) New password saved in password store or kit confirmed as "stored safely"; (4) Check key ID before `key remove`: ID and role against `restic key list`, never the currently used key; (5) Last working key: at least one key that demonstrably worked in the same flow always remains. On any error, all existing keys remain unchanged | low: user loses both everyday password and kit at the same time |

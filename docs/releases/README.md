# Releases

Kestic's version numbers come only from Git tags `v<major>.<minor>.<patch>[-<pre-release>]`. No commit changes a version: `Cargo.toml` stays at `0.0.0`, and a build takes its version from the nearest tag (details in [architecture.md §Release](../spec/architecture.md#release), German). Tags are created by [`.github/workflows/release.yml`](../../.github/workflows/release.yml) only.

| Tag pattern | Debian version | GitHub release | When |
| --- | --- | --- | --- |
| `v<major>.<minor>.<patch>` | `<major>.<minor>.<patch>` | Normal («Latest») | Maintainer runs **Release** on `main` (`major`, `minor`, `patch`) |
| `v<major>.<minor>.<patch>-rc.<k>` | `<major>.<minor>.<patch>~rc.<k>` | Pre-release | Maintainer runs **Release** on `main` (`premajor`, `preminor`, `prepatch`, `prerelease`) |
| `v<next-patch>-next.<k>` | `<next-patch>~next.<k>` | Pre-release | Automatically on every push to `next-release` |

A version without a suffix (for example `v0.6.0`, later `v1.x`) is a normal GitHub release marked «Latest». Only the branch builds (`-next.<k>` on `next-release`, legacy `v0.<n>.0-m<n>.<k>`) and the release candidates `-rc.<k>` are pre-releases, never «Latest». In apt, `~` sorts before the release, so `X.Y.Z` (and any higher release) replaces every `X.Y.Z~next.<k>` and `X.Y.Z~rc.<k>`.

## Starting a release (maintainer only)

1. Merge `next-release` (with the highlights file below) into `main` with a **merge commit** (no squash, no rebase), so the branch's pre-release tags stay in `main`'s history.
2. In GitHub: **Actions → Release → Run workflow** on `main` and pick a `bump` (npm `semver inc` semantics relative to the highest `v*` tag on `main`):
   - `patch` turns `vX.Y.Z-next.<k>` (or `-rc.<k>`) into `vX.Y.Z`, or increments the patch of a full release.
   - `minor` bumps to `vX.(Y+1).0`; `major` bumps to `v(X+1).0.0` (or strips `-rc.<k>` when already on `.0` / `.0.0`).
   - `premajor`, `preminor`, `prepatch`, and `prerelease` produce release candidates (`-rc.<k>`).
3. Leave **dry run** ticked first (dry runs also work on non-`main` branches). The `publish` job summary shows the planned tag, `prerelease`/`latest` flags, release notes, assets, and any superseded pre-releases that would be removed — without creating or deleting anything. Dry run skips `apt-repo`, attestation, publishing, and `site`; if Verify has not run on the commit, it falls back to the latest green Verify run on `main` (or continues without screenshots).
4. Run it again on `main` with **dry run** unticked. The workflow:
   - waits for the green Verify run of that commit on `main` (fails if none appears within 5 minutes; waits up to 90 minutes);
   - builds the `.deb` and, for full releases, builds and signs `apt-repo.tar.gz` (APT repository + DEP-11 metadata for KDE Discover) in the protected `apt-release` environment;
   - bundles the GUI smoke screenshots (`kestic_<version>_screenshots.zip`) and the AppStream metainfo screenshots listed in `packaging/screenshots.tsv`;
   - writes `SHA256SUMS` and creates a build provenance attestation of the `.deb` (`gh attestation verify kestic_<version>-1_amd64.deb --repo Swissbite/kestic`);
   - creates the tag through the API, uploads all assets to a draft release, downloads them back to verify filenames and `SHA256SUMS`, and publishes the release (on any difference the release stays a draft and the run fails);
   - removes superseded pre-releases (`< <tag>`) together with their tags on full releases;
   - triggers `pages.yml` on `main` to update the showcase site and publish the signed APT repository under `/apt/`.

**Asset naming:** GitHub replaces `~` with `.` on upload, so a pre-release `v1.2.1-next.3` ships `kestic_1.2.1.next.3-1_amd64.deb` (package version `1.2.1~next.3-1`). `SHA256SUMS` lists the names as uploaded, so `sha256sum -c SHA256SUMS` passes directly in the download folder.

**Recovery:** If a step fails, use **Re-run failed jobs** on the same run: it reuses its tag and replaces its own draft. **Re-run all jobs** or a new run refuses a commit that already carries a release tag. A published release is never changed.

**Access control:** Agents cannot start the workflow: the agents' GitHub App only has `actions: read`. A ruleset on `refs/tags/v*` lets only the admin role and the GitHub App «Kestic Release» create or delete version tags; the workflow uses a short-lived token of that app (variable `RELEASE_APP_CLIENT_ID`, secret `RELEASE_APP_PRIVATE_KEY`).

## Pre-releases on `next-release`

Every push to `next-release` (normally a merged pull request) publishes `v<next-patch>-next.<k>`, where `<next-patch>` is the next patch version after the highest full release tag on `main` and `k` is the number of first-parent commits since that release tag. Its notes list:
- closed (completed) non-PR issues that the merged pull request refers to (`#<n>` in its title or body);
- pull requests merged since the previous pre-release of the branch.

No highlights file or screenshots are included, `apt-repo` and `site` are skipped, and the workflow does not wait for Verify (the pull request was green before merge). Only the newest three pre-releases on `next-release` stay; older ones are deleted together with their tags, and a subsequent full release removes all superseded pre-releases (`< <tag>`). Legacy `m<n>` branches remain supported by the workflow for historical continuity.

## The highlights file

Every release (not the pre-releases) needs `docs/releases/<tag>.md`, for example `docs/releases/v1.2.0.md`. It is the only hand-written part of the release notes. The closing pull request writes it before merging into `main`. A release candidate (`v1.2.0-rc.1`) uses `docs/releases/v1.2.0.md` if it exists.

```markdown
---
milestones:
  - Example milestone title
---

Kestic 1.2.0 brings …

- **Feature highlight:** …
```

- **Front matter**, strictly in this form:
  - `milestones:` lists GitHub milestones by their exact title, one `  - <title>` line each; a title without a matching milestone is an error. Patch releases (`patch > 0`, e.g. `v1.2.1`) may omit `milestones:` when `title:` is set, so maintenance releases do not repeat a milestone's stories.
  - `title:` (optional) is the release title after the tag. Without it, a single milestone sets the title (`v1.2.0 – Example milestone title`). It is required when the file names no milestone or several milestones.
  - Any other line in the front matter is an error.
- **Body** (required): the highlights in Markdown, written for users, in English. Say what users can do now; leave out story IDs, internal names, and anything the generated parts already list.

## What the release notes contain

1. The body of the highlights file.
2. **Stories:** every closed (completed) non-PR issue of the named milestones (excluding milestone meta-issues such as halt, closing, milestone review, or audit), each with a link, and a link to the milestone. The workflow warns about open issues.
3. GitHub's generated notes: all pull requests since the previous full release (for a branch pre-release: since the branch's previous pre-release), grouped by label as configured in [`.github/release.yml`](../../.github/release.yml).

#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests scripts/check-guardrails.sh against the real repository and synthetic pass/fail cases.
# Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/.." && pwd)"
check="$here/check-guardrails.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# 1. Real repository passes cleanly.
if ! "$check" "$root" > "$tmp/out" 2> "$tmp/err"; then
    fail "real repository failed check-guardrails.sh: $(cat "$tmp/err")"
fi

reset_ws() {
    rm -rf "$tmp/ws"
    mkdir -p "$tmp/ws/site/src/content/docs" "$tmp/ws/site/src/pages" "$tmp/ws/site/src/layouts" "$tmp/ws/site/src/i18n" "$tmp/ws/docs/releases" "$tmp/ws/core"
}

expect_pass() {
    local label="$1"
    if ! "$check" "$tmp/ws" > "$tmp/out" 2> "$tmp/err"; then
        fail "$label: expected pass, got failure: $(cat "$tmp/err")"
    fi
}

expect_fail() {
    local label="$1" token="$2"
    if "$check" "$tmp/ws" > "$tmp/out" 2> "$tmp/err"; then
        fail "$label: expected failure ($token), but passed"
    elif ! grep -qF "$token" "$tmp/err"; then
        fail "$label: expected '$token' in stderr, got: $(cat "$tmp/err")"
    fi
}

# 2. Clean public copy, legitimate "Ignore upper/lower case", inline code, and historical v0.6.0.md pass.
reset_ws
cat > "$tmp/ws/README.md" <<'MD'
# Kestic

Kestic runs backups in the background and skips paths in `ignore-file`.
MD
cat > "$tmp/ws/site/src/content/docs/excludes.md" <<'MD'
---
title: Exclude rules
description: Exclude paths cleanly.
---

Enable **Ignore upper/lower case** (`--iexclude`) when needed.
MD
cat > "$tmp/ws/docs/releases/v0.6.0.md" <<'MD'
Historical v0.6.0 note mentioning MVP and secret-free stays grandfathered.
MD
cat > "$tmp/ws/site/src/pages/index.astro" <<'ASTRO'
---
const afterMvpUrl = "https://example.invalid/nach-mvp.md";
---
<main><p>Kestic backs up your files.</p></main>
ASTRO
expect_pass "clean workspace + historical v0.6.0 + Ignore upper/lower case"

# 3. Forbidden glossary term fails.
reset_ws
echo "Create a backup profile first." > "$tmp/ws/README.md"
expect_fail "glossary forbidden word 'profile'" "profile"

reset_ws
echo "Switch on advanced mode in settings." > "$tmp/ws/site/src/content/docs/guide.md"
expect_fail "glossary forbidden term 'advanced mode'" "advanced mode"

reset_ws
echo "Add an ignore list." > "$tmp/ws/docs/releases/v0.7.1.md"
expect_fail "glossary forbidden term 'ignore list'" "ignore list"

reset_ws
echo "A scheduled job runs nightly." > "$tmp/ws/README.md"
expect_fail "glossary forbidden singular 'job'" "job"

# 4. Third-party comparison name fails.
reset_ws
echo "Unlike Déjà Dup or Vorta, Kestic runs restic." > "$tmp/ws/README.md"
expect_fail "third-party comparison name" "Déjà Dup"

# 5. Anti-pattern jargon fails in new release notes & astro template.
reset_ws
echo "Each backup writes a secret-free metadata snapshot." > "$tmp/ws/docs/releases/v0.7.1.md"
expect_fail "jargon secret-free in v0.7.1.md" "secret-free"

reset_ws
cat > "$tmp/ws/site/src/pages/index.astro" <<'ASTRO'
---
const ok = true;
---
<p>Beyond the MVP milestone.</p>
ASTRO
expect_fail "jargon MVP in astro template" "MVP"

reset_ws
cat > "$tmp/ws/site/src/layouts/Base.astro" <<'ASTRO'
---
const ok = true;
---
<footer><p>MVP release</p></footer>
ASTRO
expect_fail "jargon MVP in astro layout" "MVP"

# AC-M9-217-5 (b): site/src/i18n/*.ts is covered by the single guardrail pipeline.
for i18n_file in en.ts de.ts docs-chrome.ts; do
    reset_ws
    cat > "$tmp/ws/site/src/i18n/$i18n_file" <<'TS'
export const COPY = { text: "Unlike Déjà Dup, Kestic runs restic." };
TS
    expect_fail "third-party name in site/src/i18n/$i18n_file" "Déjà Dup"

    reset_ws
    cat > "$tmp/ws/site/src/i18n/$i18n_file" <<'TS'
export const COPY = { text: "Create an MVP profile first." };
TS
    expect_fail "jargon/glossary in site/src/i18n/$i18n_file" "profile"
done

# 6. .js file under site/src/ fails.
reset_ws
echo "console.log(1);" > "$tmp/ws/site/src/helper.js"
expect_fail "js file under site/src" "helper.js"

# 7. Markdown renderer crate in Cargo.toml fails.
reset_ws
cat > "$tmp/ws/core/Cargo.toml" <<'TOML'
[dependencies]
pulldown-cmark = "0.12"
TOML
expect_fail "markdown crate in Cargo.toml" "pulldown-cmark"

reset_ws
cat > "$tmp/ws/core/Cargo.toml" <<'TOML'
[dependencies.pulldown-cmark]
version = "0.12"
TOML
expect_fail "markdown table dep in Cargo.toml" "pulldown-cmark"

reset_ws
cat > "$tmp/ws/core/Cargo.toml" <<'TOML'
[dependencies]
md = { package = "comrak", version = "0.28" }
TOML
expect_fail "markdown renamed package dep in Cargo.toml" "comrak"

# 8. Clippy-weakening flag in .devcontainer/, .github/, .cargo/, or justfile fails (single owner).
for text in \
    'cargo clippy -- -D warnings -A clippy::redundant_clone' \
    'cargo clippy -- -Aclippy::needless_pass_by_value' \
    'cargo clippy -- --allow clippy::all' \
    'cargo clippy -- --allow=clippy::all' \
    'cargo clippy -- -A "clippy::all"' \
    "cargo clippy -- -A 'clippy::all'" \
    $'cargo clippy -- -D warnings -A \\\n    clippy::all' \
    'RUSTFLAGS="--cap-lints warn" cargo clippy' \
    "export RUSTFLAGS='-A warnings'" \
    'cargo clippy -- -W clippy::redundant_clone' \
    'rust_flags+=("-A" "clippy::redundant_clone")' \
    'rustflags = ["-A", "clippy::all"]' \
    'rustflags = ["--cap-lints", "allow"]' \
    $'rustflags = [\n    "-A",\n    "clippy::all",\n]' \
    $'rust_flags=(\n    "--allow"\n    "clippy::redundant_clone"\n)'
do
    reset_ws
    mkdir -p "$tmp/ws/.devcontainer"
    printf '%s\n' "$text" > "$tmp/ws/.devcontainer/Containerfile"
    expect_fail "weakening flag in .devcontainer/Containerfile" "weakens clippy/rust lints"
done

for text in \
    'cargo clippy --workspace --all-targets -- -D warnings' \
    'read -ra rust_flags <<< "${RUSTFLAGS:-}"' \
    'rust_flags+=("--remap-path-prefix=$map")' \
    'grep -A 3 warnings log.txt'
do
    reset_ws
    mkdir -p "$tmp/ws/.github/workflows"
    printf '%s\n' "$text" > "$tmp/ws/.github/workflows/pages.yml"
    if ! out="$("$check" "$tmp/ws" 2>&1)"; then
        echo "FAIL: clean CI text should pass ($text): $out" >&2
        failures=$((failures + 1))
    fi
done

reset_ws
mkdir -p "$tmp/ws/.github"
echo 'ENV RUSTFLAGS="-A warnings"' > "$tmp/outside.txt"
ln -s "$tmp/outside.txt" "$tmp/ws/.github/link.yml"
if ! out="$("$check" "$tmp/ws" 2>&1)"; then
    echo "FAIL: symlink in .github should be ignored: $out" >&2
    failures=$((failures + 1))
fi

if [ "$failures" -ne 0 ]; then
    exit 1
fi
echo "check-guardrails: all checks passed"

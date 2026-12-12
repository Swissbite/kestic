#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests check-workflow-shells.sh against the real workflows and synthetic pass/fail cases.
# Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/../.." && pwd)"
check="$here/check-workflow-shells.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# 1. Real repository workflows pass cleanly.
if ! "$check" "$root" > "$tmp/out" 2> "$tmp/err"; then
    fail "real workflows failed check-workflow-shells.sh: $(cat "$tmp/err")"
fi

make_wf() {
    rm -rf "$tmp/ws"
    mkdir -p "$tmp/ws/.github/workflows"
    cat > "$tmp/ws/.github/workflows/ci.yml"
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

# 2. Container job with shopt and no shell: bash fails.
make_wf <<'YAML'
name: Test
jobs:
  pkg:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
      - name: Glob packages
        run: |
          shopt -s nullglob
          debs=(*.deb)
YAML
expect_fail "container job with shopt without shell: bash" "shopt"

# 3. Container job using YAML alias (`container: *image`) with Bash array fails without shell: bash.
make_wf <<'YAML'
name: Test
jobs:
  first:
    runs-on: ubuntu-latest
    container: &image
      image: ghcr.io/example/ci:1
    steps:
      - run: echo ok
  second:
    runs-on: ubuntu-latest
    container: *image
    steps:
      - run: |
          set -euo pipefail
          items=(a b)
          echo "${items[@]}"
YAML
expect_fail "container alias job with pipefail/arrays without shell: bash" "second"

# 4. Container job with `[[ ... ]]` or `<<<` fails without shell: bash.
make_wf <<'YAML'
name: Test
jobs:
  c:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
      - run: |
          if [[ -n "$FOO" ]]; then
            cat <<< "$FOO"
          fi
YAML
expect_fail "container job with [[ ... ]] without shell: bash" "[[ ... ]]"

# 5. Container job with step `shell: bash` passes.
make_wf <<'YAML'
name: Test
jobs:
  pkg:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
      - name: Glob packages
        shell: bash
        run: |
          set -euo pipefail
          shopt -s nullglob
          debs=(*.deb)
          if [[ "${#debs[@]}" -eq 1 ]]; then echo "${debs[0]}"; fi
YAML
expect_pass "container job with step shell: bash passes"

# 6. Container job inheriting job-level `defaults.run.shell: bash` passes.
make_wf <<'YAML'
name: Test
jobs:
  pkg:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    defaults:
      run:
        shell: bash
    steps:
      - run: |
          shopt -s nullglob
          echo "${#arr[@]}"
YAML
expect_pass "container job with job defaults.run.shell: bash passes"

# 7. Varying step indentation across jobs and indent-4 step sequences still get checked.
make_wf <<'YAML'
name: Test
jobs:
  first:
    runs-on: ubuntu-latest
    steps:
    - name: Indent 4 step
      run: echo ok
  second:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
        - name: Indent 8 step
          run: |
            shopt -s nullglob
YAML
expect_fail "varying step_indent across jobs still checks second container job" "second"

make_wf <<'YAML'
name: Test
jobs:
  compact:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
    - name: Indent 4 container step
      run: |
        shopt -s nullglob
YAML
expect_fail "indent-4 step sequence in container job still checked" "compact"

# 8. 1-space block indent, explicit `|2` indent, and plain multiline `run:` scalars are checked.
make_wf <<'YAML'
name: Test
jobs:
  one_space:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
      - run: |
         shopt -s nullglob
YAML
expect_fail "1-space block indent in container job" "one_space"

make_wf <<'YAML'
name: Test
jobs:
  explicit_indent:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
      - run: |2
          shopt -s nullglob
YAML
expect_fail "explicit |2 block indent in container job" "explicit_indent"

make_wf <<'YAML'
name: Test
jobs:
  plain_multiline:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
      - run:
          [[ -n "$FOO" ]]
YAML
expect_fail "plain multiline scalar run in container job" "plain_multiline"

# 9. Host job (no container:) and POSIX-only container job pass.
make_wf <<'YAML'
name: Test
jobs:
  host:
    runs-on: ubuntu-latest
    steps:
      - run: |
          set -euo pipefail
          shopt -s nullglob
  container_posix:
    runs-on: ubuntu-latest
    container: ghcr.io/example/ci:1
    steps:
      - name: Run POSIX script
        run: |
          # comment mentioning shopt and pipefail is ignored
          rm -rf target/debian
          echo "${{ needs.ci-image.outputs.image }}"
          .github/scripts/ci-just.sh deb
YAML
expect_pass "host job and POSIX container job pass"

if [ "$failures" -ne 0 ]; then
    exit 1
fi
echo "check-workflow-shells: all checks passed"

#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests verify-parallel.sh with a fake step runner: independent steps run at the same time, a step
# starts only after its dependencies succeeded, each step's output is printed as one block under
# its name, a failing step fails the run with its output and its name, terminates the steps still
# running together with their child processes and skips the ones not started, a terminated script
# ends its steps, and an unknown dependency, a dependency cycle or no step at all is refused. Also
# checks that
# the `verify` recipe runs the same steps as before with the dependencies they need. Part of
# `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
script="$here/verify-parallel.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# The fake runner: step <name> appends "start <name>" and "end <name>" to the event file, prints
# two lines and behaves as the file steps/<name> says (sleep seconds, then "ok" or "fail"). With a
# third word "spawn", it also starts a child process that appends "late <name>" after one second,
# standing in for the compilers and tests a real step starts.
cat > "$tmp/runner" << 'EOF'
#!/usr/bin/env bash
set -euo pipefail
dir="$(dirname -- "$0")"
read -r seconds result spawn < "$dir/steps/$1"
echo "start $1" >> "$dir/events"
if [[ "$spawn" == spawn ]]; then
    (sleep 1 && echo "late $1" >> "$dir/events") &
fi
echo "$1 line one"
sleep "$seconds"
echo "$1 line two"
echo "end $1" >> "$dir/events"
[[ "$result" == ok ]]
EOF
chmod +x "$tmp/runner"
mkdir "$tmp/steps"

# step <name> <seconds> <ok|fail> [spawn]
step() {
    echo "$2 $3 ${4:-}" > "$tmp/steps/$1"
}

# run <args…>: runs the script, keeps stdout+stderr in $tmp/out and the status in $status.
run() {
    : > "$tmp/events"
    status=0
    VERIFY_RUNNER="$tmp/runner" "$script" "$@" > "$tmp/out" 2>&1 || status=$?
}

# Line number of the first line equal to $1 in the event file, or 0.
event_at() {
    grep -nxF -- "$1" "$tmp/events" | head -n 1 | cut -d: -f1 || true
}

# Text of the block of step $1 in the output: from its header to its footer.
block() {
    sed -n "/^==> $1: [a-zA-Z]* after/,/^<== $1:/p" "$tmp/out"
}

# --- All steps pass ---
step a 1 ok
step b 1 ok
step c 0 ok
run a b c:a,b
[[ $status -eq 0 ]] || fail "all pass: status $status"
start_b="$(event_at "start b")"
end_a="$(event_at "end a")"
[[ -n "$start_b" && -n "$end_a" && "$start_b" -lt "$end_a" ]] ||
    fail "independent steps a and b do not run at the same time"
start_c="$(event_at "start c")"
end_b="$(event_at "end b")"
[[ -n "$start_c" && "$start_c" -gt "$end_a" && "$start_c" -gt "$end_b" ]] ||
    fail "step c starts before its dependencies a and b ended"
for name in a b c; do
    expected="$(printf '%s line one\n%s line two' "$name" "$name")"
    [[ "$(block "$name" | sed '1d;$d')" == "$expected" ]] ||
        fail "the output block of step $name is not its two lines"
done
grep -q '^verify: all steps passed' "$tmp/out" || fail "all pass: no closing line"

# --- A failing step ---
step a 0 fail
step b 30 ok spawn
step c 0 ok
run a b c:a
[[ $status -eq 1 ]] || fail "failing step: status $status, expected 1"
grep -q '^==> a: FAILED after' "$tmp/out" || fail "the failed step is not marked FAILED"
[[ "$(block a | sed '1d;$d')" == "$(printf 'a line one\na line two')" ]] ||
    fail "the output of the failed step is missing"
grep -q '^verify: FAILED in step «a»; not started: c$' "$tmp/out" ||
    fail "the closing line does not name the failed step and the skipped one"
[[ "$(event_at "start c")" == "" ]] || fail "a step that depends on the failed one started"
grep -q '^==> b: terminated because «a» failed' "$tmp/out" ||
    fail "the running step b is not reported as terminated"
[[ "$(event_at "end b")" == "" ]] || fail "the running step b was not terminated"
grep -q '^==> b: ok' "$tmp/out" && fail "the terminated step b is reported as passed"
sleep 1.5
[[ "$(event_at "late b")" == "" ]] || fail "a child process of the terminated step b kept running"

# --- The script is terminated ---
step a 30 ok spawn
step b 30 ok
: > "$tmp/events"
VERIFY_RUNNER="$tmp/runner" "$script" a b > "$tmp/out" 2>&1 &
script_pid=$!
for _ in $(seq 50); do
    [[ -n "$(event_at "start a")" && -n "$(event_at "start b")" ]] && break
    sleep 0.1
done
kill -TERM "$script_pid"
status=0
wait "$script_pid" || status=$?
[[ $status -eq 130 ]] || fail "terminated script: status $status, expected 130"
sleep 1.5
[[ "$(event_at "late a")" == "" ]] || fail "a child process of step a outlived the terminated script"
[[ "$(event_at "end a")$(event_at "end b")" == "" ]] || fail "a step outlived the terminated script"

# --- Wrong arguments ---
run a:missing
[[ $status -eq 2 ]] || fail "unknown dependency: status $status, expected 2"
[[ -s "$tmp/events" ]] && fail "a step ran despite an unknown dependency"
run a a
[[ $status -eq 2 ]] || fail "duplicate step: status $status, expected 2"
step a 0 ok
step b 0 ok
step c 0 ok
run a:b b:a c
[[ $status -eq 2 ]] || fail "dependency cycle: status $status, expected 2"
grep -q 'could never start: a b$' "$tmp/out" || fail "the cycle message does not name a and b"
[[ -s "$tmp/events" ]] && fail "a step ran despite a dependency cycle"
run a:a
[[ $status -eq 2 ]] || fail "step depending on itself: status $status, expected 2"
run
[[ $status -eq 2 ]] || fail "no steps: status $status, expected 2"

# --- The verify recipe ---
recipe="$(just --justfile "$here/../justfile" --show verify)"
for part in "scripts/verify-parallel.sh" " _static-checks " " _clippy " " deb " \
    " _build-test-harness " " _smoke-run:_build-test-harness " " _nextest:_build-test-harness,deb"; do
    if ! grep -qF -- "$part" <<< "$recipe "; then
        fail "the verify recipe lacks «$part»"
    fi
done

if ((failures > 0)); then
    echo "test-verify-parallel: $failures failure(s)" >&2
    exit 1
fi
echo "test-verify-parallel: ok"

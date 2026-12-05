#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Runs the steps of `just verify` in parallel where they do not depend on each other.
#
# Usage: verify-parallel.sh <name>[:<dependency>,…] …
#
# Each step runs as `$VERIFY_RUNNER <name>` (default `just`) as soon as all its dependencies have
# succeeded. A step's output goes to a log file and is printed as one block, headed by the step's
# name, once the step ends, so the outputs of parallel steps do not mix. The first failing step
# stops the run: steps still running are terminated, steps not started are skipped, and the
# script exits with status 1 after naming the failed step. Part of `just verify`.
set -euo pipefail

runner="${VERIFY_RUNNER:-just}"

declare -a names=()
declare -A deps=() state=() pid=() started=()

if (($# == 0)); then
    echo "verify: no steps given" >&2
    exit 2
fi

for spec in "$@"; do
    name="${spec%%:*}"
    if [[ -z "$name" || -n "${state[$name]+x}" ]]; then
        echo "verify: empty or duplicate step «$name»" >&2
        exit 2
    fi
    names+=("$name")
    state[$name]=waiting
    deps[$name]=""
    if [[ "$spec" == *:* ]]; then
        deps[$name]="${spec#*:}"
    fi
done
for name in "${names[@]}"; do
    IFS=, read -ra list <<< "${deps[$name]}"
    for dep in "${list[@]}"; do
        if [[ -z "${state[$dep]+x}" ]]; then
            echo "verify: step «$name» depends on unknown step «$dep»" >&2
            exit 2
        fi
    done
done

# Every step must be reachable: a step that depends on itself, directly or through other steps,
# would never start.
declare -A reachable=()
progress=1
while ((progress)); do
    progress=0
    for name in "${names[@]}"; do
        [[ -n "${reachable[$name]+x}" ]] && continue
        IFS=, read -ra list <<< "${deps[$name]}"
        all=1
        for dep in "${list[@]}"; do
            [[ -n "${reachable[$dep]+x}" ]] || all=0
        done
        if ((all)); then
            reachable[$name]=1
            progress=1
        fi
    done
done
if ((${#reachable[@]} < ${#names[@]})); then
    cyclic=()
    for name in "${names[@]}"; do
        [[ -n "${reachable[$name]+x}" ]] || cyclic+=("$name")
    done
    echo "verify: dependency cycle, these steps could never start: ${cyclic[*]}" >&2
    exit 2
fi

logs="$(mktemp -d)"
cleanup() {
    for name in "${names[@]}"; do
        if [[ "${state[$name]}" == running ]]; then
            kill -TERM -- "-${pid[$name]}" 2> /dev/null || true
        fi
    done
    wait 2> /dev/null || true
    rm -rf "$logs"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP QUIT PIPE

# True when every dependency of step $1 has succeeded.
ready() {
    local dep list
    IFS=, read -ra list <<< "${deps[$1]}"
    for dep in "${list[@]}"; do
        [[ "${state[$dep]}" == ok ]] || return 1
    done
}

# Starts step $1 in its own process group, so that terminating it also ends its children.
start() {
    started[$1]=$SECONDS
    setsid "$runner" "$1" > "$logs/$1.log" 2>&1 < /dev/null &
    pid[$1]=$!
    state[$1]=running
    echo "==> $1: started"
}

# Prints the output block of the ended step $1 with its result $2.
report() {
    local seconds=$((SECONDS - started[$1]))
    echo "==> $1: $2 after ${seconds}s, output:"
    cat "$logs/$1.log"
    echo "<== $1: $2"
}

failed=""
while :; do
    if [[ -z "$failed" ]]; then
        for name in "${names[@]}"; do
            if [[ "${state[$name]}" == waiting ]] && ready "$name"; then
                start "$name"
            fi
        done
    fi
    running=()
    for name in "${names[@]}"; do
        if [[ "${state[$name]}" == running ]]; then
            running+=("${pid[$name]}")
        fi
    done
    ((${#running[@]} > 0)) || break

    # `wait -n -p` returns when any step ends and names its process.
    status=0
    ended=""
    wait -n -p ended "${running[@]}" || status=$?
    name=""
    for candidate in "${names[@]}"; do
        if [[ "${state[$candidate]}" == running && "${pid[$candidate]}" == "$ended" ]]; then
            name="$candidate"
        fi
    done
    if [[ -z "$name" ]]; then
        echo "verify: wait returned status $status without naming a running step" >&2
        exit 1
    fi
    if ((status == 0)); then
        state[$name]=ok
        report "$name" ok
    else
        state[$name]=failed
        report "$name" FAILED
        failed="$name"
        for other in "${names[@]}"; do
            if [[ "${state[$other]}" == running ]]; then
                kill -TERM -- "-${pid[$other]}" 2> /dev/null || true
                wait "${pid[$other]}" 2> /dev/null || true
                state[$other]=cancelled
                echo "==> $other: terminated because «$failed» failed"
            fi
        done
    fi
done

if [[ -n "$failed" ]]; then
    skipped=()
    for name in "${names[@]}"; do
        [[ "${state[$name]}" == waiting ]] && skipped+=("$name")
    done
    echo "verify: FAILED in step «$failed»${skipped[*]:+; not started: ${skipped[*]}}" >&2
    exit 1
fi
echo "verify: all steps passed (${SECONDS}s)"

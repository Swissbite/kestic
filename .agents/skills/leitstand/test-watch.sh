#!/usr/bin/env bash
#
# Tests the forge and local events of watch.sh against fake gh, pane and df helpers that run the
# real --jq filters over raw GitHub JSON: question: only after the agent's comment, external: with
# the number of withheld items, full 40-char SHAs on pr: events, forge-error: on failed gh calls,
# date-scoped prompt:/disk: events, and empty/octal-safe subagent minute parsing.
# Usage: test-watch.sh <trust jq file>
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
trust="$(realpath "${1:?usage: test-watch.sh <trust jq file>}")"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
fix="$tmp/fixtures"
mkdir -p "$tmp/bin" "$tmp/repo" "$tmp/config/leitstand"

# Fake gh: `api [--paginate] repos/<o>/<r>/<rest>` reads fixture <rest> with / ? & = : replaced
# by _, `pr list --base <b>` reads pr-list-<b>, `pr view <n>` reads pr-view-<n>; the call's --jq
# filter runs over it. A missing fixture is an empty list; a file <fixture>.fail makes the call fail.
cat > "$tmp/bin/gh" <<'FAKE'
#!/usr/bin/env bash
key= filter=
if [[ "${1:-} ${2:-}" == "pr list" ]]; then
    key=pr-list
elif [[ "${1:-} ${2:-}" == "pr view" ]]; then
    key="pr-view-${3:-}"
fi
while [[ $# -gt 0 ]]; do
    case "$1" in
        --jq) filter="$2"; shift ;;
        --base) [[ "$key" == pr-list ]] && key="pr-list-$2"; shift ;;
        repos/*) [[ -z "$key" ]] && key="$(tr '/?&=:' '_____' <<< "${1#repos/*/*/}")" ;;
    esac
    shift
done
file="$FAKE_FIXTURES/$key"
[[ -f "$file.fail" ]] && exit 1
if [[ ! -f "$file" ]]; then
    if [[ "$key" == pr-view-* ]]; then
        echo '{}' | jq -r "$filter"
    else
        echo '[]' | jq -r "$filter"
    fi
    exit 0
fi
jq -r "$filter" "$file"
FAKE
# The loop sleeps between polls; here one second is enough.
printf '#!/usr/bin/env bash\nexec /bin/sleep 1\n' > "$tmp/bin/sleep"
# Fake pane helper prints $FAKE_PANE_FILE when set.
cat > "$tmp/bin/fake-pane" <<'PANE'
#!/usr/bin/env bash
[[ -n "${FAKE_PANE_FILE:-}" && -r "$FAKE_PANE_FILE" ]] && cat "$FAKE_PANE_FILE"
true
PANE
# Fake df delegates to /bin/df unless $FAKE_DISK_AVAIL is set.
cat > "$tmp/bin/df" <<'DF'
#!/usr/bin/env bash
if [[ -n "${FAKE_DISK_AVAIL:-}" ]]; then
    printf 'Avail\n%s\n' "$FAKE_DISK_AVAIL"
    exit 0
fi
exec /bin/df "$@"
DF
chmod +x "$tmp/bin/gh" "$tmp/bin/sleep" "$tmp/bin/fake-pane" "$tmp/bin/df"

base_env() {
    cat > "$tmp/config/leitstand/test.env" <<EOF
LEITSTAND_REPO=$tmp/repo
LEITSTAND_AGENTS="agent-a|next-release|Snapshots & UX polish"
LEITSTAND_TRUST_JQ=$trust
LEITSTAND_CHECKS="verify"
LEITSTAND_DISK_MIN_GB=0
LEITSTAND_PROMPT_PATTERN=
LEITSTAND_LIMIT_PATTERN=
LEITSTAND_SUBAGENT_PATTERN=
EOF
}
base_env
export PATH="$tmp/bin:$PATH" FAKE_FIXTURES="$fix" XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state"
failures=0

fail() {
    echo "FAIL: $*" >&2
    failures=$((failures + 1))
}

M='{"login":"Swissbite","id":205621,"type":"User"}'
A='{"login":"kestic-agent[bot]","id":359840804,"type":"Bot"}'
O='{"login":"mallory","id":4242,"type":"User"}'
SHA='0123456789abcdef0123456789abcdef01234567'
HOUR="$(date +%Y%m%d%H)"

# run: one watch pass from a fresh state (time budget 0: the loop still polls once); its event lines
# in $out (keeping disk: lines only when $KEEP_DISK is set) and stderr in $err.
run() {
    local err_file="$tmp/watch.stderr"
    rm -rf "$XDG_STATE_HOME"
    if [[ -n "${KEEP_DISK:-}" ]]; then
        out="$("$here/watch.sh" test 0 2>"$err_file" | grep -v '^[0-9][0-9]:[0-9][0-9] ' || true)"
    else
        out="$("$here/watch.sh" test 0 2>"$err_file" | grep -v '^[0-9][0-9]:[0-9][0-9] ' | grep -v '^disk:' || true)"
    fi
    err="$(<"$err_file")"
}

# run_keep_state: same as run(), preserving $XDG_STATE_HOME so SEEN deduplication can be tested.
run_keep_state() {
    local err_file="$tmp/watch.stderr"
    if [[ -n "${KEEP_DISK:-}" ]]; then
        out="$("$here/watch.sh" test 0 2>"$err_file" | grep -v '^[0-9][0-9]:[0-9][0-9] ' || true)"
    else
        out="$("$here/watch.sh" test 0 2>"$err_file" | grep -v '^[0-9][0-9]:[0-9][0-9] ' | grep -v '^disk:' || true)"
    fi
    err="$(<"$err_file")"
}

reset() {
    rm -rf "$fix"
    mkdir -p "$fix"
    echo '[{"number":3,"title":"Snapshots & UX polish"},{"number":4,"title":"Previous release"}]' \
        > "$fix/milestones_state_all_per_page_100"
}

# issue <n> <author> <labels> <updated>: one open issue of the milestone (JSON object)
issue() {
    printf '{"number":%s,"user":%s,"labels":%s,"updated_at":"%s"}' "$1" "$2" "$3" "$4"
}

# comments <n> "<time> <user variable>"…
comments() {
    local n="$1" items=() t u
    shift
    for entry in "$@"; do
        read -r t u <<< "$entry"
        items+=("{\"created_at\":\"$t\",\"user\":${!u}}")
    done
    (IFS=,; echo "[${items[*]}]") > "$fix/issues_${n}_comments_per_page_100"
}

# pull <n> <author> <head repository> [<head ref>]: one open pull request into next-release
pull() {
    local ref="${4:-}"
    if [[ -n "$ref" ]]; then
        printf '{"number":%s,"user":%s,"updated_at":"2026-11-27T10:00:00Z","head":{"ref":"%s","repo":{"full_name":"%s"}},"base":{"repo":{"full_name":"Swissbite/kestic"}}}' \
            "$1" "$2" "$ref" "$3"
    else
        printf '{"number":%s,"user":%s,"updated_at":"2026-11-27T10:00:00Z","head":{"repo":{"full_name":"%s"}},"base":{"repo":{"full_name":"Swissbite/kestic"}}}' \
            "$1" "$2" "$3"
    fi
}

# checks <n> <conclusion> [<isCrossRepository>]: the pr list entry with a full 40-char headRefOid
checks() {
    printf '{"number":%s,"isCrossRepository":%s,"isDraft":false,"headRefOid":"%s","statusCheckRollup":[{"name":"verify","conclusion":"%s"}]}' \
        "$1" "${3:-false}" "$SHA" "$2"
}

held='[{"name":"needs-maintainer"}]'

# question: only when the agent's comment is the last one by the maintainer or the agent
reset
echo "[$(issue 5 "$M" "$held" 2026-11-27T10:00:00Z), $(issue 6 "$M" "$held" 2026-11-27T10:00:00Z),
    $(issue 7 "$M" "$held" 2026-11-27T10:00:00Z), $(issue 8 "$M" '[]' 2026-11-27T10:00:00Z)]" \
    > "$fix/issues_milestone_3_state_open_per_page_100"
comments 5 "2026-11-27T09:00:00Z M" "2026-11-27T09:30:00Z A"
comments 6 "2026-11-27T09:00:00Z A" "2026-11-27T09:30:00Z M"
comments 7 "2026-11-27T09:00:00Z O"
comments 8 "2026-11-27T09:00:00Z A"
run
grep -qx "question:next-release:#5:2026-11-27T09:30:00Z" <<< "$out" || fail "question: the agent's last comment on a held issue not reported"
! grep -q "question:next-release:#6:" <<< "$out" || fail "question: reported although the maintainer answered last"
! grep -q "question:next-release:#7:" <<< "$out" || fail "question: an outsider's comment counts as a question"
! grep -q "question:next-release:#8:" <<< "$out" || fail "question: reported for an issue that is not held"

# An outsider's comment after the agent's question does not hide it
reset
echo "[$(issue 5 "$M" "$held" 2026-11-27T10:00:00Z)]" > "$fix/issues_milestone_3_state_open_per_page_100"
comments 5 "2026-11-27T09:00:00Z A" "2026-11-27T09:30:00Z O"
run
grep -qx "question:next-release:#5:2026-11-27T09:00:00Z" <<< "$out" || fail "question: an outsider's later comment hides the agent's question"
grep -qx "external:next-release:#5:1" <<< "$out" || fail "question: the outsider's comment not counted"

# external: withheld items on milestone issues, the outsider's issue body included
reset
echo "[$(issue 5 "$M" '[]' 2026-11-27T10:00:00Z), $(issue 6 "$O" '[]' 2026-11-27T10:00:00Z),
    $(issue 7 "$O" '[{"name":"adopted"}]' 2026-11-27T10:00:00Z), $(issue 8 "$M" '[]' 2026-11-27T10:00:00Z)]" \
    > "$fix/issues_milestone_3_state_open_per_page_100"
comments 5 "2026-11-27T09:00:00Z O" "2026-11-27T09:10:00Z O" "2026-11-27T09:20:00Z M"
comments 6 "2026-11-27T09:00:00Z A"
comments 8 "2026-11-27T09:00:00Z A" "2026-11-27T09:10:00Z M"
echo '[{"created_at":"2026-11-27T09:00:00Z","user":null},{"created_at":"2026-11-27T09:10:00Z","user":{"login":"Swissbite","id":1,"type":"User"}}]' \
    > "$fix/issues_7_comments_per_page_100"
run
grep -qx "external:next-release:#5:2" <<< "$out" || fail "external: two outsider comments not counted"
grep -qx "external:next-release:#6:1" <<< "$out" || fail "external: the outsider's issue body not counted"
grep -qx "external:next-release:#7:2" <<< "$out" || fail "external: comment without user and fake maintainer login not counted"
! grep -q "external:next-release:#8:" <<< "$out" || fail "external: reported for an issue without withheld items"

# Pull requests: only the agent's own (App, not a fork) are judged and counted, with full 40-char SHA
reset
echo "[$(pull 21 "$A" Swissbite/kestic), $(pull 22 "$A" mallory/kestic), $(pull 23 "$O" Swissbite/kestic),
    $(pull 24 "$M" Swissbite/kestic)]" > "$fix/pulls_base_next-release_state_open_per_page_100"
echo "[$(checks 21 SUCCESS), $(checks 22 SUCCESS true), $(checks 23 FAILURE), $(checks 24 SUCCESS)]" > "$fix/pr-list-next-release"
comments 21 "2026-11-27T09:00:00Z O"
echo '[{"submitted_at":"2026-11-27T09:00:00Z","user":'"$O"'},{"submitted_at":"2026-11-27T09:05:00Z","user":'"$M"'}]' \
    > "$fix/pulls_21_reviews_per_page_100"
echo '[{"created_at":"2026-11-27T09:00:00Z","user":'"$O"'}]' > "$fix/pulls_21_comments_per_page_100"
comments 22 "2026-11-27T09:00:00Z O"
run
grep -qx "pr:next-release:ready:21:$SHA" <<< "$out" || fail "pr: the agent's own green pull request not ready with full SHA (got: $out)"
! grep -q "pr:next-release:[a-z]*:22:" <<< "$out" || fail "pr: a fork's pull request reported"
! grep -q "pr:next-release:[a-z]*:23:" <<< "$out" || fail "pr: an outsider's pull request in the repository reported"
! grep -q "pr:next-release:[a-z]*:24:" <<< "$out" || fail "pr: a pull request the App did not open reported"
grep -qx "external:next-release:#21:3" <<< "$out" || fail "external: withheld comment, review and review comment on the own pull request"
! grep -q "external:next-release:#22:" <<< "$out" || fail "external: counted on a fork's pull request"

# A red check on the agent's own pull request is reported with full SHA, on a fork's never
reset
echo "[$(pull 21 "$A" Swissbite/kestic), $(pull 22 "$A" mallory/kestic)]" > "$fix/pulls_base_next-release_state_open_per_page_100"
echo "[$(checks 21 FAILURE), $(checks 22 FAILURE true)]" > "$fix/pr-list-next-release"
run
grep -qx "pr:next-release:red:21:$SHA" <<< "$out" || fail "pr: the agent's own red pull request not reported with full SHA (got: $out)"
! grep -q "pr:next-release:red:22:" <<< "$out" || fail "pr: a fork's red pull request reported"

# LEITSTAND_MAIN_PRS: emits full 40-char SHA when green and forge-error:main on failure
reset
cat >> "$tmp/config/leitstand/test.env" <<'EOF'
LEITSTAND_MAIN_PRS="99"
EOF
printf '{"number":99,"state":"OPEN","isDraft":false,"headRefOid":"%s","statusCheckRollup":[{"name":"verify","conclusion":"SUCCESS"}]}' "$SHA" \
    > "$fix/pr-view-99"
run
grep -qx "pr:main:ready:99:$SHA" <<< "$out" || fail "pr:main: ready event missing or truncated SHA (got: $out)"
printf '{"number":99,"state":"CLOSED","isDraft":false,"headRefOid":"%s","statusCheckRollup":[{"name":"verify","conclusion":"SUCCESS"}]}' "$SHA" \
    > "$fix/pr-view-99"
run
[[ -z "$out" ]] || fail "pr:main: closed PR reported (got: $out)"
echo "fail" > "$fix/pr-view-99.fail"
run
grep -qx "forge-error:main:$HOUR" <<< "$out" || fail "forge-error:main: not reported on pr view failure (got: $out)"
base_env

# Default required checks (verify + CodeQL) when LEITSTAND_CHECKS is unset
reset
sed -i '/^LEITSTAND_CHECKS=/d' "$tmp/config/leitstand/test.env"
echo "[$(pull 31 "$A" Swissbite/kestic), $(pull 32 "$A" Swissbite/kestic), $(pull 33 "$A" Swissbite/kestic)]" \
    > "$fix/pulls_base_next-release_state_open_per_page_100"
cat > "$fix/pr-list-next-release" <<EOF
[
  {"number":31,"isCrossRepository":false,"isDraft":false,"headRefOid":"$SHA","statusCheckRollup":[{"name":"verify","conclusion":"SUCCESS"},{"name":"CodeQL","conclusion":"SUCCESS"}]},
  {"number":32,"isCrossRepository":false,"isDraft":false,"headRefOid":"$SHA","statusCheckRollup":[{"name":"verify","conclusion":"SUCCESS"}]},
  {"number":33,"isCrossRepository":false,"isDraft":false,"headRefOid":"$SHA","statusCheckRollup":[{"name":"verify","conclusion":"SUCCESS"},{"name":"CodeQL","conclusion":"FAILURE"}]}
]
EOF
run
grep -qx "pr:next-release:ready:31:$SHA" <<< "$out" || fail "default checks: verify+CodeQL green not ready (got: $out)"
! grep -q "pr:next-release:[a-z]*:32:" <<< "$out" || fail "default checks: missing CodeQL treated as ready/red (got: $out)"
grep -qx "pr:next-release:red:33:$SHA" <<< "$out" || fail "default checks: CodeQL failure not reported as red (got: $out)"
base_env

# Failing forge requests are always reported (before piping), not taken for «no news»
reset
echo "[$(issue 5 "$M" "$held" 2026-11-27T10:00:00Z)]" > "$fix/issues_milestone_3_state_open_per_page_100"
echo "fail" > "$fix/issues_5_comments_per_page_100.fail"
run
grep -qx "forge-error:next-release:$HOUR" <<< "$out" || fail "forge-error: issue comments failure not reported"

reset
echo "fail" > "$fix/milestones_state_all_per_page_100.fail"
run
grep -qx "forge-error:next-release:$HOUR" <<< "$out" || fail "forge-error: milestones failure not reported"

reset
echo "fail" > "$fix/issues_milestone_3_state_open_per_page_100.fail"
run
grep -qx "forge-error:next-release:$HOUR" <<< "$out" || fail "forge-error: milestone issues failure not reported"

reset
echo "[$(pull 21 "$A" Swissbite/kestic)]" > "$fix/pulls_base_next-release_state_open_per_page_100"
echo "fail" > "$fix/pr-list-next-release.fail"
run
grep -qx "forge-error:next-release:$HOUR" <<< "$out" || fail "forge-error: pr list failure not reported"

reset
echo "fail" > "$fix/pulls_base_next-release_state_open_per_page_100.fail"
run
grep -qx "forge-error:next-release:$HOUR" <<< "$out" || fail "forge-error: pulls list failure not reported"

reset
echo "[$(pull 21 "$A" Swissbite/kestic)]" > "$fix/pulls_base_next-release_state_open_per_page_100"
echo "fail" > "$fix/pulls_21_reviews_per_page_100.fail"
run
grep -qx "forge-error:next-release:$HOUR" <<< "$out" || fail "forge-error: pr reviews failure not reported"

# prompt: is date-scoped (YYYYMMDDHH), deduplicated within the same hour, and recurs for a new date/hour
reset
export FAKE_PANE_FILE="$tmp/pane.txt"
cat >> "$tmp/config/leitstand/test.env" <<EOF
LEITSTAND_AGENT_PANE='fake-pane {agent}'
LEITSTAND_PROMPT_PATTERN='Do you want to proceed'
EOF
printf 'Do you want to proceed?\n' > "$FAKE_PANE_FILE"
run
grep -qx "prompt:agent-a:$HOUR" <<< "$out" || fail "prompt: expected date-scoped hour $HOUR (got: $out)"
run_keep_state
! grep -q "^prompt:agent-a:" <<< "$out" || fail "prompt: repeated within same hour (got: $out)"
base_env

# subagent: guards empty and octal-looking minute values (08m, 030m) with zero stderr errors
reset
cat >> "$tmp/config/leitstand/test.env" <<EOF
LEITSTAND_AGENT_PANE='fake-pane {agent}'
LEITSTAND_SUBAGENT_PATTERN='◯ .*'
LEITSTAND_SUBAGENT_MAX_MIN=25
EOF
cat > "$FAKE_PANE_FILE" <<'EOF'
◯ malformed-no-time
◯ octal-below 08m 10s
EOF
run
[[ -z "$err" ]] || fail "subagent: unexpected stderr on empty/08m lines: $err"
! grep -q "^subagent:" <<< "$out" || fail "subagent: false positive for empty/08m lines (got: $out)"
cat > "$FAKE_PANE_FILE" <<'EOF'
◯ malformed-no-time
◯ octal-below 08m 10s
◯ octal-above 030m 05s
EOF
run
[[ -z "$err" ]] || fail "subagent: unexpected stderr on 030m line: $err"
grep -qx "subagent:agent-a:over-25min:$HOUR" <<< "$out" || fail "subagent: failed to parse 030m 05s as decimal 30 >= 25 (got: $out)"
unset FAKE_PANE_FILE
base_env

# disk: is date-scoped (YYYYMMDDHH) and parses leading zeros as base-10
reset
sed -i 's/^LEITSTAND_DISK_MIN_GB=.*/LEITSTAND_DISK_MIN_GB=25/' "$tmp/config/leitstand/test.env"
export KEEP_DISK=1 FAKE_DISK_AVAIL=08G
run
[[ -z "$err" ]] || fail "disk: unexpected stderr on 08G: $err"
grep -qx "disk:below-25G:$HOUR" <<< "$out" || fail "disk: missing date-scoped below-25G (got: $out)"
grep -qx "disk:below-15G:$HOUR" <<< "$out" || fail "disk: missing date-scoped below-15G (got: $out)"
! grep -q "^disk:below-8G:" <<< "$out" || fail "disk: unexpected below-8G for 08G free (got: $out)"
unset KEEP_DISK FAKE_DISK_AVAIL
base_env

# Without the trust file the loop does not start
sed -i "s|^LEITSTAND_TRUST_JQ=.*|LEITSTAND_TRUST_JQ=$tmp/missing.jq|" "$tmp/config/leitstand/test.env"
rc=0
"$here/watch.sh" test 0 > /dev/null 2>&1 || rc=$?
[[ "$rc" == 2 ]] || fail "missing trust file: exit $rc, expected 2"

# Single-instance lock at <state>/leitstand/<instance>/lock
sed -i "s|^LEITSTAND_TRUST_JQ=.*|LEITSTAND_TRUST_JQ=$trust|" "$tmp/config/leitstand/test.env"
reset
rm -rf "$XDG_STATE_HOME"
mkdir -p "$XDG_STATE_HOME/leitstand/test"
echo 99999 > "$XDG_STATE_HOME/leitstand/test/pid"
(
    exec 9>"$XDG_STATE_HOME/leitstand/test/lock"
    flock -x 9
    rc=0
    "$here/watch.sh" test 1 > /dev/null 2>&1 || rc=$?
    [[ "$rc" == 3 ]] || exit 10
) || fail "lock: second loop did not exit 3"

if ((failures > 0)); then
    echo "test-watch: $failures failure(s)" >&2
    exit 1
fi
echo "test-watch: ok"

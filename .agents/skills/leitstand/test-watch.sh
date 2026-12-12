#!/usr/bin/env bash
#
# Tests the forge events of watch.sh against a fake gh that runs the real --jq filters over raw
# GitHub JSON: question: only after the agent's comment, external: with the number of withheld
# items, and pull requests from forks or other authors never reported as ready or red.
# Usage: test-watch.sh <trust jq file>
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
trust="$(realpath "${1:?usage: test-watch.sh <trust jq file>}")"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
fix="$tmp/fixtures"
mkdir -p "$tmp/bin" "$tmp/repo" "$tmp/config/leitstand"

# Fake gh: `api [--paginate] repos/<o>/<r>/<rest>` reads fixture <rest> with / ? & = : replaced
# by _, `pr list --base <b>` reads pr-list-<b>; the call's --jq filter runs over it. A missing
# fixture is an empty list; a file <fixture>.fail makes the call fail.
cat > "$tmp/bin/gh" <<'FAKE'
#!/usr/bin/env bash
key= filter=
[[ "$1 $2" == "pr list" ]] && key=pr-list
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
[[ -f "$file" ]] || { echo '[]' | jq -r "$filter"; exit 0; }
jq -r "$filter" "$file"
FAKE
# The loop sleeps between polls; here one second is enough.
printf '#!/usr/bin/env bash\nexec /bin/sleep 1\n' > "$tmp/bin/sleep"
chmod +x "$tmp/bin/gh" "$tmp/bin/sleep"

cat > "$tmp/config/leitstand/test.env" <<EOF
LEITSTAND_REPO=$tmp/repo
LEITSTAND_MAINTAINER=Swissbite
LEITSTAND_AGENTS="agent-a|m6|M6 Test"
LEITSTAND_TRUST_JQ=$trust
LEITSTAND_CHECKS="verify"
LEITSTAND_DISK_MIN_GB=0
LEITSTAND_PROMPT_PATTERN=
LEITSTAND_LIMIT_PATTERN=
LEITSTAND_SUBAGENT_PATTERN=
EOF
export PATH="$tmp/bin:$PATH" FAKE_FIXTURES="$fix" XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state"
failures=0

fail() {
    echo "FAIL: $*" >&2
    failures=$((failures + 1))
}

M='{"login":"Swissbite","id":205621,"type":"User"}'
A='{"login":"kestic-agent[bot]","id":359840804,"type":"Bot"}'
O='{"login":"mallory","id":4242,"type":"User"}'

# run: one watch pass from a fresh state (time budget 0: the loop still polls once); its event lines
# in $out.
run() {
    rm -rf "$XDG_STATE_HOME"
    out="$("$here/watch.sh" test 0 | grep -v '^[0-9][0-9]:[0-9][0-9] ' | grep -v '^disk:' || true)"
}

reset() {
    rm -rf "$fix"
    mkdir -p "$fix"
    echo '[{"number":3,"title":"M6 Test"},{"number":4,"title":"M5 Old"}]' > "$fix/milestones_state_all_per_page_100"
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

# pull <n> <author> <head repository> [<head ref>]: one open pull request into m6 (JSON object)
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

# checks <n> <conclusion>: the pr list entry (not a fork) with one required check
checks() {
    printf '{"number":%s,"isCrossRepository":%s,"isDraft":false,"headRefOid":"abcdef0123","statusCheckRollup":[{"name":"verify","conclusion":"%s"}]}' \
        "$1" "${3:-false}" "$2"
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
grep -qx "question:m6:#5:2026-11-27T09:30:00Z" <<< "$out" || fail "question: the agent's last comment on a held issue not reported"
! grep -q "question:m6:#6:" <<< "$out" || fail "question: reported although the maintainer answered last"
! grep -q "question:m6:#7:" <<< "$out" || fail "question: an outsider's comment counts as a question"
! grep -q "question:m6:#8:" <<< "$out" || fail "question: reported for an issue that is not held"

# An outsider's comment after the agent's question does not hide it
reset
echo "[$(issue 5 "$M" "$held" 2026-11-27T10:00:00Z)]" > "$fix/issues_milestone_3_state_open_per_page_100"
comments 5 "2026-11-27T09:00:00Z A" "2026-11-27T09:30:00Z O"
run
grep -qx "question:m6:#5:2026-11-27T09:00:00Z" <<< "$out" || fail "question: an outsider's later comment hides the agent's question"
grep -qx "external:m6:#5:1" <<< "$out" || fail "question: the outsider's comment not counted"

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
grep -qx "external:m6:#5:2" <<< "$out" || fail "external: two outsider comments not counted"
grep -qx "external:m6:#6:1" <<< "$out" || fail "external: the outsider's issue body not counted"
grep -qx "external:m6:#7:2" <<< "$out" || fail "external: comment without user and fake maintainer login not counted"
! grep -q "external:m6:#8:" <<< "$out" || fail "external: reported for an issue without withheld items"

# Pull requests: only the agent's own (App, not a fork) are judged and counted
reset
echo "[$(pull 21 "$A" Swissbite/kestic), $(pull 22 "$A" mallory/kestic), $(pull 23 "$O" Swissbite/kestic),
    $(pull 24 "$M" Swissbite/kestic)]" > "$fix/pulls_base_m6_state_open_per_page_100"
echo "[$(checks 21 SUCCESS), $(checks 22 SUCCESS true), $(checks 23 FAILURE), $(checks 24 SUCCESS)]" > "$fix/pr-list-m6"
comments 21 "2026-11-27T09:00:00Z O"
echo '[{"submitted_at":"2026-11-27T09:00:00Z","user":'"$O"'},{"submitted_at":"2026-11-27T09:05:00Z","user":'"$M"'}]' \
    > "$fix/pulls_21_reviews_per_page_100"
echo '[{"created_at":"2026-11-27T09:00:00Z","user":'"$O"'}]' > "$fix/pulls_21_comments_per_page_100"
comments 22 "2026-11-27T09:00:00Z O"
run
grep -qx "pr:m6:ready:21:abcdef0" <<< "$out" || fail "pr: the agent's own green pull request not ready"
! grep -q "pr:m6:[a-z]*:22:" <<< "$out" || fail "pr: a fork's pull request reported"
! grep -q "pr:m6:[a-z]*:23:" <<< "$out" || fail "pr: an outsider's pull request in the repository reported"
! grep -q "pr:m6:[a-z]*:24:" <<< "$out" || fail "pr: a pull request the App did not open reported"
grep -qx "external:m6:#21:3" <<< "$out" || fail "external: withheld comment, review and review comment on the own pull request"
! grep -q "external:m6:#22:" <<< "$out" || fail "external: counted on a fork's pull request"

# A red check on the agent's own pull request is reported, on a fork's never
reset
echo "[$(pull 21 "$A" Swissbite/kestic), $(pull 22 "$A" mallory/kestic)]" > "$fix/pulls_base_m6_state_open_per_page_100"
echo "[$(checks 21 FAILURE), $(checks 22 FAILURE true)]" > "$fix/pr-list-m6"
run
grep -qx "pr:m6:red:21:abcdef0" <<< "$out" || fail "pr: the agent's own red pull request not reported"
! grep -q "pr:m6:red:22:" <<< "$out" || fail "pr: a fork's red pull request reported"

# A failing forge request is reported, not taken for «no news»
reset
echo "[$(issue 5 "$M" "$held" 2026-11-27T10:00:00Z)]" > "$fix/issues_milestone_3_state_open_per_page_100"
echo "fail" > "$fix/issues_5_comments_per_page_100.fail"
run
grep -q "^forge-error:m6:" <<< "$out" || fail "forge error: not reported"

# Without the trust file the loop does not start
sed -i "s|^LEITSTAND_TRUST_JQ=.*|LEITSTAND_TRUST_JQ=$tmp/missing.jq|" "$tmp/config/leitstand/test.env"
rc=0
"$here/watch.sh" test 0 > /dev/null 2>&1 || rc=$?
[[ "$rc" == 2 ]] || fail "missing trust file: exit $rc, expected 2"

# Legacy single-instance mode (no owners file, no LEITSTAND_PROJECT/LEITSTAND_DEFAULT_OWNER):
# keeps per-project lock at <state>/leitstand/<project>/lock and never creates an owners file.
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
) || fail "legacy lock: second loop did not exit 3"
[[ ! -e "$XDG_STATE_HOME/leitstand/test/owners" ]] || fail "legacy mode: created owners file unexpectedly"

# --- Multi-instance tests: ownership, default owner, inbox dialog channel, handover ---

# Fake agent-state helper reading per-agent state from $FAKE_STATES/<agent> and logging calls.
cat > "$tmp/bin/fake-agent-state" <<'STATE'
#!/usr/bin/env bash
[[ -n "${FAKE_STATE_LOG:-}" ]] && printf '%s\n' "$1" >> "$FAKE_STATE_LOG"
file="$FAKE_STATES/$1"
[[ -r "$file" ]] && cat "$file" || echo "off 0 0 ok 0"
STATE
chmod +x "$tmp/bin/fake-agent-state"
export FAKE_STATES="$tmp/states"
export FAKE_STATE_LOG="$tmp/state-calls.log"

make_multi_env() {
    local inst="$1" agents="$2" def="${3-}"
    {
        cat <<EOF
LEITSTAND_PROJECT=multi
LEITSTAND_REPO=$tmp/repo
LEITSTAND_MAINTAINER=Swissbite
LEITSTAND_AGENTS="$agents"
LEITSTAND_AGENT_STATE='fake-agent-state {agent}'
LEITSTAND_TRUST_JQ=$trust
LEITSTAND_CHECKS="verify"
LEITSTAND_DISK_MIN_GB=0
LEITSTAND_PROMPT_PATTERN=
LEITSTAND_LIMIT_PATTERN=
LEITSTAND_SUBAGENT_PATTERN=
EOF
        if [[ -n "$def" ]]; then
            echo "LEITSTAND_DEFAULT_OWNER=$def"
        fi
    } > "$tmp/config/leitstand/$inst.env"
}

run_inst() {
    local inst="$1" raw
    raw=$("$here/watch.sh" "$inst" 0) || return $?
    grep -v '^[0-9][0-9]:[0-9][0-9] ' <<< "$raw" | grep -v '^disk:' || true
}

reset_multi() {
    reset
    rm -rf "$XDG_STATE_HOME" "$FAKE_STATES" "$FAKE_STATE_LOG"
    mkdir -p "$XDG_STATE_HOME/leitstand/multi" "$FAKE_STATES"
    make_multi_env inst-a "agent-a|m6|M6 Test" 1
    make_multi_env inst-b "agent-b|m6|M6 Test" 0
}

# 1. Two instances with separate agents: every agent, issue and PR event appears at exactly one
#    instance, and neither instance runs LEITSTAND_AGENT_STATE on the other's agent.
reset_multi
LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" own agent:agent-a inst-a active
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own agent:agent-b inst-b active
[[ "$(stat -c %a "$XDG_STATE_HOME/leitstand/multi/owners")" == 600 ]] || fail "own: owners file not mode 600"
echo "stopped 5 100 ok 0" > "$FAKE_STATES/agent-a"
echo "crashed 6 100 ok 0" > "$FAKE_STATES/agent-b"
echo "[$(issue 5 "$M" "$held" 2026-12-05T22:00:00Z), $(issue 6 "$M" "$held" 2026-12-05T22:00:00Z)]" \
    > "$fix/issues_milestone_3_state_open_per_page_100"
comments 5 "2026-12-05T21:00:00Z A"
comments 6 "2026-12-05T21:10:00Z A" "2026-12-05T21:15:00Z O"
echo "[$(pull 21 "$A" Swissbite/kestic agent/issue-5), $(pull 22 "$A" Swissbite/kestic agent/issue-6)]" \
    > "$fix/pulls_base_m6_state_open_per_page_100"
echo "[$(checks 21 SUCCESS), $(checks 22 FAILURE)]" > "$fix/pr-list-m6"
comments 22 "2026-12-05T21:20:00Z O"

# inst-b runs first (records agent-b's active issue without inst-a ever probing agent-b).
: > "$FAKE_STATE_LOG"
out_b=$(run_inst inst-b)
! grep -qx "agent-a" "$FAKE_STATE_LOG" || fail "multi: inst-b ran agent-state on foreign agent-a"

: > "$FAKE_STATE_LOG"
out_a=$(run_inst inst-a)
! grep -qx "agent-b" "$FAKE_STATE_LOG" || fail "multi: inst-a ran agent-state on foreign agent-b"

grep -qx "state:agent-a:stopped_5_100_ok_0" <<< "$out_a" || fail "multi: inst-a missed agent-a state"
grep -qx "question:m6:#5:2026-12-05T21:00:00Z" <<< "$out_a" || fail "multi: inst-a missed issue #5 question"
grep -qx "pr:m6:ready:21:abcdef0" <<< "$out_a" || fail "multi: inst-a missed PR #21 ready"
! grep -qE "agent-b|#6|:22:" <<< "$out_a" || fail "multi: inst-a reported inst-b event: $out_a"

grep -qx "state:agent-b:crashed_6_100_ok_0" <<< "$out_b" || fail "multi: inst-b missed agent-b state"
grep -qx "question:m6:#6:2026-12-05T21:10:00Z" <<< "$out_b" || fail "multi: inst-b missed issue #6 question"
grep -qx "external:m6:#6:1" <<< "$out_b" || fail "multi: inst-b missed issue #6 external"
grep -qx "pr:m6:red:22:abcdef0" <<< "$out_b" || fail "multi: inst-b missed PR #22 red"
grep -qx "external:m6:#22:1" <<< "$out_b" || fail "multi: inst-b missed PR #22 external"
! grep -qE "agent-a|#5|:21:" <<< "$out_b" || fail "multi: inst-b reported inst-a event: $out_b"

# Per-instance locks are independent: holding inst-a's lock does not block inst-b.
(
    exec 9>"$XDG_STATE_HOME/leitstand/multi/instances/inst-a/lock"
    flock -x 9
    "$here/watch.sh" inst-b 0 > /dev/null 2>&1
) || fail "multi: inst-a lock blocked inst-b"

# 2. Unowned events appear only at the default-owner instance (LEITSTAND_DEFAULT_OWNER=1).
reset_multi
LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" own agent:agent-a inst-a active
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own agent:agent-b inst-b active
echo "busy 5 100 ok 0" > "$FAKE_STATES/agent-a"
echo "busy 6 100 ok 0" > "$FAKE_STATES/agent-b"
echo "[$(issue 7 "$M" "$held" 2026-12-05T22:00:00Z)]" \
    > "$fix/issues_milestone_3_state_open_per_page_100"
comments 7 "2026-12-05T21:00:00Z A" "2026-12-05T21:05:00Z O"
echo "[$(pull 23 "$A" Swissbite/kestic agent/issue-7), $(pull 24 "$A" Swissbite/kestic chore/misc)]" \
    > "$fix/pulls_base_m6_state_open_per_page_100"
echo "[$(checks 23 SUCCESS), $(checks 24 FAILURE)]" > "$fix/pr-list-m6"

out_a=$(run_inst inst-a)
out_b=$(run_inst inst-b)

grep -qx "question:m6:#7:2026-12-05T21:00:00Z" <<< "$out_a" || fail "default-owner: inst-a missed unowned #7 question"
grep -qx "external:m6:#7:1" <<< "$out_a" || fail "default-owner: inst-a missed unowned #7 external"
grep -qx "pr:m6:ready:23:abcdef0" <<< "$out_a" || fail "default-owner: inst-a missed unowned PR #23"
grep -qx "pr:m6:red:24:abcdef0" <<< "$out_a" || fail "default-owner: inst-a missed non-issue PR #24"
[[ -z "$out_b" ]] || fail "default-owner: non-default inst-b reported unowned events: $out_b"

# 2b. When owners exists and LEITSTAND_DEFAULT_OWNER is unset, the instance whose name equals
#     the project stays the default owner unless LEITSTAND_DEFAULT_OWNER=0 is explicitly set.
reset_multi
make_multi_env multi "agent-a|m6|M6 Test"
make_multi_env inst-b "agent-b|m6|M6 Test"
LEITSTAND_INSTANCE=multi "$here/leitstand-msg.sh" own agent:agent-a multi active
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own agent:agent-b inst-b active
echo "busy 5 100 ok 0" > "$FAKE_STATES/agent-a"
echo "busy 6 100 ok 0" > "$FAKE_STATES/agent-b"
echo "[$(issue 7 "$M" "$held" 2026-12-05T22:00:00Z)]" \
    > "$fix/issues_milestone_3_state_open_per_page_100"
comments 7 "2026-12-05T21:00:00Z A"

out_main=$(run_inst multi)
out_b=$(run_inst inst-b)
grep -qx "question:m6:#7:2026-12-05T21:00:00Z" <<< "$out_main" || fail "implicit-default: project-named instance missed unowned #7"
[[ -z "$out_b" ]] || fail "implicit-default: secondary instance reported unowned #7: $out_b"

make_multi_env multi "agent-a|m6|M6 Test" 0
rm -f "$XDG_STATE_HOME/leitstand/multi/seen"
out_main=$(run_inst multi)
[[ -z "$out_main" ]] || fail "implicit-default: LEITSTAND_DEFAULT_OWNER=0 did not disable default ownership: $out_main"

# 3. Dialog channel: message wakes only recipient, enforces 0600, disappears after done,
#    and `send` works even for a recipient named after a subcommand (`list`).
reset_multi
echo "busy 5 100 ok 0" > "$FAKE_STATES/agent-a"
echo "busy 6 100 ok 0" > "$FAKE_STATES/agent-b"
msg_id=$(LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" inst-b "Handover #5" <<< "PR #21 is green and ready.")
[[ -n "$msg_id" ]] || fail "msg: leitstand-msg.sh printed no message id"
msg_file="$XDG_STATE_HOME/leitstand/multi/inbox/inst-b/$msg_id"
[[ -f "$msg_file" ]] || fail "msg: message file not created"
[[ "$(stat -c %a "$msg_file")" == 600 ]] || fail "msg: expected mode 600, got $(stat -c %a "$msg_file")"
[[ "$(stat -c %a "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b")" == 700 ]] || fail "msg: inbox dir not mode 700"

out_a=$(run_inst inst-a)
out_b=$(run_inst inst-b)
! grep -q "msg:" <<< "$out_a" || fail "msg: sender inst-a woken by message for inst-b"
grep -qx "msg:inst-a:$msg_id" <<< "$out_b" || fail "msg: recipient inst-b missed msg:inst-a:$msg_id (got: $out_b)"

list_out=$(LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" list)
grep -q "^$msg_id	inst-a	.*	Handover #5$" <<< "$list_out" || fail "msg: list missing message ($list_out)"
read_out=$(LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" read "$msg_id")
grep -q "BEGIN LEITSTAND MESSAGE" <<< "$read_out" || fail "msg: read not framed"
grep -q "PR #21 is green and ready." <<< "$read_out" || fail "msg: read missing body"

LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" done "$msg_id"
[[ ! -e "$msg_file" && -f "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b/done/$msg_id" ]] || fail "msg: done did not move file"
[[ -z "$(LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" list)" ]] || fail "msg: list not empty after done"
rm -f "$XDG_STATE_HOME/leitstand/multi/instances/inst-b/seen"
out_b=$(run_inst inst-b)
! grep -q "msg:inst-a:$msg_id" <<< "$out_b" || fail "msg: re-reported after done"

reserved_id=$(LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" send list "Ping" <<< "hi")
[[ -f "$XDG_STATE_HOME/leitstand/multi/inbox/list/$reserved_id" ]] || fail "msg: send failed for reserved recipient name"

# 4. Handover via locked `leitstand-msg.sh own`: unconfirmed handover keeps ownership with sender;
#    after confirmation only receiver reports. Also verifies German alias `übergabe` (4-col).
reset_multi
echo "stopped 5 100 ok 0" > "$FAKE_STATES/agent-a"
echo "busy 6 100 ok 0" > "$FAKE_STATES/agent-b"
echo "[$(issue 5 "$M" "$held" 2026-12-05T22:00:00Z), $(issue 8 "$M" "$held" 2026-12-05T22:00:00Z)]" \
    > "$fix/issues_milestone_3_state_open_per_page_100"
comments 5 "2026-12-05T21:00:00Z A"
comments 8 "2026-12-05T21:05:00Z A"
echo "[$(pull 21 "$A" Swissbite/kestic agent/issue-5)]" > "$fix/pulls_base_m6_state_open_per_page_100"
echo "[$(checks 21 SUCCESS)]" > "$fix/pr-list-m6"

LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" own agent:agent-a inst-a active
LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" own issue:5 inst-a active
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own agent:agent-b inst-b active

# A initiates handover to B (auto-preserves previous owner inst-a).
LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" own agent:agent-a inst-b handover
LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" own issue:5 inst-b handover
# Also test a manual 4-col German handover line for #8.
echo "issue:8 | inst-b | übergabe | 2026-12-05T22:30:00Z" >> "$XDG_STATE_HOME/leitstand/multi/owners"

: > "$FAKE_STATE_LOG"
out_a=$(run_inst inst-a)
! grep -qx "agent-b" "$FAKE_STATE_LOG" || fail "handover pending: inst-a ran agent-state on agent-b"
: > "$FAKE_STATE_LOG"
out_b=$(run_inst inst-b)
! grep -qx "agent-a" "$FAKE_STATE_LOG" || fail "handover pending: inst-b ran agent-state on agent-a before confirmation"
grep -qx "state:agent-a:stopped_5_100_ok_0" <<< "$out_a" || fail "handover pending: inst-a lost agent-a before confirmation"
grep -qx "question:m6:#5:2026-12-05T21:00:00Z" <<< "$out_a" || fail "handover pending: inst-a lost #5 before confirmation"
grep -qx "pr:m6:ready:21:abcdef0" <<< "$out_a" || fail "handover pending: inst-a lost PR #21 before confirmation"
grep -qx "question:m6:#8:2026-12-05T21:05:00Z" <<< "$out_a" || fail "handover pending: inst-a lost 4-col #8 before confirmation"
[[ -z "$out_b" ]] || fail "handover pending: inst-b reported events before confirmation: $out_b"

# B confirms handover by setting rows to active via `own`.
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own agent:agent-a inst-b active
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own issue:5 inst-b active
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own issue:8 inst-b active
rm -f "$XDG_STATE_HOME/leitstand/multi/instances/inst-a/seen" \
      "$XDG_STATE_HOME/leitstand/multi/instances/inst-b/seen"

: > "$FAKE_STATE_LOG"
out_a=$(run_inst inst-a)
! grep -qx "agent-a" "$FAKE_STATE_LOG" || fail "handover confirmed: inst-a still ran agent-state on agent-a"
: > "$FAKE_STATE_LOG"
out_b=$(run_inst inst-b)
grep -qx "agent-a" "$FAKE_STATE_LOG" || fail "handover confirmed: inst-b did not poll handed-over agent-a"
[[ -z "$out_a" ]] || fail "handover confirmed: inst-a still reported handed-over events: $out_a"
grep -qx "state:agent-a:stopped_5_100_ok_0" <<< "$out_b" || fail "handover confirmed: inst-b missed agent-a"
grep -qx "question:m6:#5:2026-12-05T21:00:00Z" <<< "$out_b" || fail "handover confirmed: inst-b missed #5"
grep -qx "pr:m6:ready:21:abcdef0" <<< "$out_b" || fail "handover confirmed: inst-b missed PR #21"
grep -qx "question:m6:#8:2026-12-05T21:05:00Z" <<< "$out_b" || fail "handover confirmed: inst-b missed #8"

LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own remove issue:8
own_list=$(LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" own list)
! grep -q "^issue:8 " <<< "$own_list" || fail "own: remove did not delete issue:8"

# 5. Security & hardening: malformed owners keys, symlinks, empty LEITSTAND_DEFAULT_OWNER,
#    header/body boundary, framing without trailing newline, and agent-issues cleanup.
reset_multi
echo "busy 5 100 ok 0" > "$FAKE_STATES/agent-a"
echo "busy 6 100 ok 0" > "$FAKE_STATES/agent-b"
cat > "$XDG_STATE_HOME/leitstand/multi/owners" <<EOF
agent:foo;touch $tmp/pwned | inst-a | active | 2026-12-05T22:00:00Z
agent:../../escape | inst-a | active | 2026-12-05T22:00:00Z
agent: | inst-a | active | 2026-12-05T22:00:00Z
agent:agent-a | inst-a | active | 2026-12-05T22:00:00Z
EOF
out_a=$(run_inst inst-a)
[[ ! -e "$tmp/pwned" ]] || fail "security: command injection via owners agent key"

# Symlink in inbox must be ignored by watch.sh and refused by read/done without chmodding target.
mkdir -p "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b"
printf 'secret' > "$tmp/outside-secret"
chmod 644 "$tmp/outside-secret"
ln -s "$tmp/outside-secret" "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b/evil-link"
out_b=$(run_inst inst-b)
! grep -q "evil-link" <<< "$out_b" || fail "security: watch.sh reported symlinked inbox entry"
! LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" read evil-link >/dev/null 2>&1 || fail "security: read followed symlink"
! LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" done evil-link >/dev/null 2>&1 || fail "security: done followed symlink"
[[ "$(stat -c %a "$tmp/outside-secret")" == 644 ]] || fail "security: done changed symlink target permissions"
rm -f "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b/evil-link"

# Body line starting with "From:" after blank line must not be parsed as From header;
# body without trailing newline must keep END marker on its own line; read works after done.
printf 'To: inst-b\n\nFrom: spoofed\n' > "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b/no-from-msg"
chmod 600 "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b/no-from-msg"
out_b=$(run_inst inst-b)
grep -qx "msg:unknown:no-from-msg" <<< "$out_b" || fail "security: body From: parsed as header ($out_b)"
rm -f "$XDG_STATE_HOME/leitstand/multi/inbox/inst-b/no-from-msg"

no_nl_id=$(printf 'no-newline-body' | LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" inst-b "Framing")
framed=$(LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" read "$no_nl_id")
grep -qx "no-newline-body" <<< "$framed" || fail "framing: body line merged with END marker"
grep -q "^=== END LEITSTAND MESSAGE " <<< "$framed" || fail "framing: END marker not on its own line"
LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" done "$no_nl_id"
framed_done=$(LEITSTAND_INSTANCE=inst-b "$here/leitstand-msg.sh" read "$no_nl_id")
grep -qx "no-newline-body" <<< "$framed_done" || fail "msg: read from done/ failed"

# Empty LEITSTAND_DEFAULT_OWNER= in legacy single-instance env must NOT drop unowned events.
reset
rm -rf "$XDG_STATE_HOME"
echo "LEITSTAND_DEFAULT_OWNER=" >> "$tmp/config/leitstand/test.env"
echo "[$(issue 5 "$M" "$held" 2026-11-27T10:00:00Z)]" > "$fix/issues_milestone_3_state_open_per_page_100"
comments 5 "2026-11-27T09:00:00Z A"
out=$(run_inst test)
grep -qx "question:m6:#5:2026-11-27T09:00:00Z" <<< "$out" || fail "default-owner: empty LEITSTAND_DEFAULT_OWNER dropped events"

# agent-issues file is removed when the owned agent stops working on an issue.
reset_multi
LEITSTAND_INSTANCE=inst-a "$here/leitstand-msg.sh" own agent:agent-a inst-a active
echo "busy 5 100 ok 0" > "$FAKE_STATES/agent-a"
run_inst inst-a >/dev/null
[[ -f "$XDG_STATE_HOME/leitstand/multi/agent-issues/agent-a" ]] || fail "agent-issues: not created for busy agent"
echo "off 0 0 ok 0" > "$FAKE_STATES/agent-a"
run_inst inst-a >/dev/null
[[ ! -e "$XDG_STATE_HOME/leitstand/multi/agent-issues/agent-a" ]] || fail "agent-issues: not cleaned up when agent went off"

if ((failures > 0)); then
    echo "test-watch: $failures failure(s)" >&2
    exit 1
fi
echo "test-watch: ok"

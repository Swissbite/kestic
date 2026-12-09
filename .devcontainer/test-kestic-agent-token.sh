#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause
#
# Tests the GitHub App token of kestic-agent.sh with a throwaway RSA key, a fake
# curl and a fake podman: the exact requests, a JWT that verifies with the key,
# the installation token reaching the container unchanged through stdin, neither
# key nor token in any argv, renewal only when due, and failures that store
# nothing. Also tests store-token and state of kestic-agent-inner.sh.

set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" \
    XDG_CONFIG_HOME="$tmp/xdg-config" \
    XDG_DATA_HOME="$tmp/xdg-data" \
    XDG_CACHE_HOME="$tmp/xdg-cache" \
    XDG_STATE_HOME="$tmp/xdg-state" \
    XDG_RUNTIME_DIR="$tmp/xdg-runtime"
unset KESTIC_AGENT_REPO KESTIC_AGENT_NAME CLAUDE_CONFIG_DIR GIT_CONFIG_GLOBAL
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR"
failures=0

fail() {
    echo "FAIL: $*" >&2
    failures=$((failures + 1))
}

openssl genrsa -out "$tmp/key.pem" 2048 2>/dev/null
openssl rsa -in "$tmp/key.pem" -pubout -out "$tmp/pub.pem" 2>/dev/null
# Installation tokens carry dots and dashes besides letters, digits and _.
TOKEN=ghs_Test.Token-0123456789_abcdef.ABCDEF-xyz
export FAKE_TOKEN="$TOKEN" FAKE_KEY="$tmp/key.pem" FAKE_DIR="$tmp" KESTIC_AGENT_APP_ID=123456 \
    FAKE_INSTALLATION='{"id":4711,"account":{"login":"Swissbite","id":99}}' \
    FAKE_ACCESS="{\"token\":\"$TOKEN\",\"expires_at\":\"2026-11-22T13:00:00Z\",\"repository_selection\":\"selected\"}"

# Fake podman: records every call (one argument per line), answers what
# kestic-agent.sh asks, keeps what store-token receives on stdin.
mkdir -p "$tmp/bin"
cat > "$tmp/bin/podman" <<'FAKE'
#!/usr/bin/env bash
{ printf '%s\n' "$@"; echo ---; } >> "$FAKE_DIR/podman.log"
case "$1" in
    container) echo "${FAKE_RUNNING:-true}" ;;
    secret) cat "$FAKE_KEY" ;;
    exec)
        case "${@: -1}" in
            store-token) cat > "$FAKE_DIR/stored" ;;
            token-age) echo "$FAKE_AGE" ;;
            state) echo "idle 5 100" ;;
            limit-reset) echo "${FAKE_RESET:-0}" ;;
            show-token) echo "$FAKE_TOKEN" ;;
        esac ;;
esac
FAKE
# Fake curl: records its arguments, with the descriptor of the header file
# replaced by @FD, and the header file's content; answers by URL.
cat > "$tmp/bin/curl" <<'FAKE'
#!/usr/bin/env bash
for arg in "$@"; do
    if [[ "$arg" == @/dev/fd/* || "$arg" == @/proc/* ]]; then
        cat "${arg#@}" >> "$FAKE_DIR/headers"
        arg=@FD
    fi
    printf '%s\n' "$arg"
done >> "$FAKE_DIR/curl.log"
echo --- >> "$FAKE_DIR/curl.log"
case "${@: -1}" in
    */installation) [[ -n "$FAKE_INSTALLATION" ]] || { echo '{"message":"Not Found"}'; exit 22; }
        echo "$FAKE_INSTALLATION" ;;
    */access_tokens) [[ -n "$FAKE_ACCESS" ]] || { echo '{"message":"Forbidden"}'; exit 22; }
        echo "$FAKE_ACCESS" ;;
    */installation/token) ;;
    *) exit 22 ;;
esac
FAKE
chmod +x "$tmp/bin/podman" "$tmp/bin/curl"
export PATH="$tmp/bin:$PATH"

reset() {
    rm -f "$tmp/podman.log" "$tmp/curl.log" "$tmp/headers" "$tmp/stored"
    export FAKE_AGE=none FAKE_RUNNING=true
}

# --- a new token on request -------------------------------------------------
reset
"$here/kestic-agent.sh" token || fail "token: exit $?"

expected_curl="--silent
--show-error
--fail-with-body
--max-time
30
-X
GET
-H
Accept: application/vnd.github+json
-H
X-GitHub-Api-Version: 2022-11-28
-H
@FD
https://api.github.com/repos/Swissbite/kestic/installation
---
--silent
--show-error
--fail-with-body
--max-time
30
-X
POST
-H
Accept: application/vnd.github+json
-H
X-GitHub-Api-Version: 2022-11-28
--data
{\"repositories\":[\"kestic\"]}
-H
@FD
https://api.github.com/app/installations/4711/access_tokens
---"
[[ "$(cat "$tmp/curl.log")" == "$expected_curl" ]] ||
    fail "token: curl arguments differ:"$'\n'"$(diff <(echo "$expected_curl") "$tmp/curl.log")"

[[ "$(cat "$tmp/stored" 2>/dev/null)" == "$TOKEN" ]] || fail "token: the container did not receive the token unchanged"
tr '\n' ' ' < "$tmp/podman.log" | grep -qF -- \
    "--- exec -i kestic-agent /usr/local/lib/kestic-agent/entrypoint.sh --drop kestic-agent store-token ---" ||
    fail "token: store-token not run with stdin as kesticci in container kestic-agent"
key_line="$(sed -n 2p "$tmp/key.pem")"
for log in podman.log curl.log; do
    ! grep -qF -- "$TOKEN" "$tmp/$log" || fail "token: the installation token appears in the arguments ($log)"
    ! grep -qF -- "$key_line" "$tmp/$log" || fail "token: the private key appears in the arguments ($log)"
done

# The JWT: same bearer for both requests, RS256, issuer = App ID, at most 10
# minutes, and a signature that verifies with the public key.
mapfile -t bearers < <(sed -n 's/^Authorization: Bearer //p' "$tmp/headers")
[[ ${#bearers[@]} == 2 && "${bearers[0]}" == "${bearers[1]}" ]] || fail "token: expected one bearer for two requests"
jwt="${bearers[0]:-x.x.x}"
! grep -qF -- "$jwt" "$tmp/curl.log" || fail "token: the JWT appears in curl's arguments"
python3 -I - "$jwt" "$tmp" <<'PY' || fail "token: JWT header or claims wrong"
import base64, json, sys, time
jwt, out = sys.argv[1], sys.argv[2]
part = lambda p: base64.urlsafe_b64decode(p + "=" * (-len(p) % 4))
head, claims, sig = jwt.split(".")
assert json.loads(part(head)) == {"typ": "JWT", "alg": "RS256"}, part(head)
c = json.loads(part(claims))
now = int(time.time())
assert c["iss"] == "123456", c
assert c["exp"] - c["iat"] == 600 and now - 120 <= c["iat"] <= now - 59 and c["exp"] <= now + 600, c
open(f"{out}/signed", "w").write(f"{head}.{claims}")
open(f"{out}/sig", "wb").write(part(sig))
PY
openssl dgst -sha256 -verify "$tmp/pub.pem" -signature "$tmp/sig" "$tmp/signed" >/dev/null 2>&1 ||
    fail "token: the JWT signature does not verify with the App's key"

# --- renewal by agent-state ---------------------------------------------------
reset
export FAKE_AGE=100
[[ "$("$here/kestic-agent.sh" agent-state 2>/dev/null)" == "idle 5 100 ok 0" ]] || fail "agent-state, fresh token: state line"
[[ ! -e "$tmp/curl.log" ]] || fail "agent-state, fresh token: renewed although not due"
[[ "$(FAKE_RESET=1795407000 "$here/kestic-agent.sh" agent-state 2>/dev/null)" == "idle 5 100 ok 1795407000" ]] ||
    fail "agent-state: limit reset time missing from the state line"
reset
export FAKE_AGE=2401
[[ "$("$here/kestic-agent.sh" agent-state 2>/dev/null)" == "idle 5 100 ok 0" ]] || fail "agent-state, old token: state line"
[[ "$(cat "$tmp/stored" 2>/dev/null)" == "$TOKEN" ]] || fail "agent-state, old token: not renewed"
reset
[[ "$("$here/kestic-agent.sh" agent-state 2>/dev/null)" == "idle 5 100 ok 0" ]] || fail "agent-state, no token: state line"
[[ "$(cat "$tmp/stored" 2>/dev/null)" == "$TOKEN" ]] || fail "agent-state, no token: not renewed"
reset
export FAKE_RUNNING=false
[[ "$("$here/kestic-agent.sh" agent-state 2>/dev/null)" == "off 0 0 ok 0" ]] || fail "agent-state, container off: state line"
[[ ! -e "$tmp/curl.log" ]] || fail "agent-state, container off: asked GitHub for a token"

# --- failures store nothing -----------------------------------------------------
reset
if KESTIC_AGENT_APP_ID=abc "$here/kestic-agent.sh" token 2>/dev/null; then fail "token without App ID: succeeded"; fi
[[ ! -e "$tmp/curl.log" ]] || fail "token without App ID: called GitHub"
reset
if FAKE_INSTALLATION= "$here/kestic-agent.sh" token 2>/dev/null; then fail "token, App not installed: succeeded"; fi
[[ ! -e "$tmp/stored" ]] || fail "token, App not installed: stored something"
[[ "$(FAKE_INSTALLATION= "$here/kestic-agent.sh" agent-state 2>/dev/null)" == "idle 5 100 failed 0" ]] ||
    fail "agent-state, renewal fails: state line missing or not marked failed"
reset
if FAKE_ACCESS= "$here/kestic-agent.sh" token 2>/dev/null; then fail "token refused by GitHub: succeeded"; fi
[[ ! -e "$tmp/stored" ]] || fail "token refused by GitHub: stored something"
reset
KESTIC_AGENT_NAME=other-box "$here/kestic-agent.sh" token || fail "token, other container: exit $?"
tr '\n' ' ' < "$tmp/podman.log" | grep -qF -- "--- exec -i other-box " ||
    fail "token, other container: KESTIC_AGENT_NAME not used"

# --- stop revokes the token with itself ----------------------------------------
reset
"$here/kestic-agent.sh" stop > /dev/null || fail "stop: exit $?"
expected_revoke="--silent
--show-error
--fail-with-body
--max-time
30
-X
DELETE
-H
Accept: application/vnd.github+json
-H
X-GitHub-Api-Version: 2022-11-28
-H
@FD
https://api.github.com/installation/token
---"
[[ "$(cat "$tmp/curl.log" 2>/dev/null)" == "$expected_revoke" ]] || fail "stop: revoke request differs"
[[ "$(cat "$tmp/headers" 2>/dev/null)" == "Authorization: Bearer $TOKEN" ]] || fail "stop: not revoked with the token itself"
! grep -qF -- "$TOKEN" "$tmp/curl.log" "$tmp/podman.log" || fail "stop: the token appears in the arguments"
grep -qx stop "$tmp/podman.log" || fail "stop: container not stopped"
reset
export FAKE_RUNNING=false
"$here/kestic-agent.sh" stop > /dev/null || fail "stop, container off: exit $?"
[[ ! -e "$tmp/curl.log" ]] || fail "stop, container off: called GitHub"

# --- kestic-agent-inner.sh: store-token, state and limit-reset ----------------------
# Isolate from any root-owned /usr/local/lib/kestic-agent/agent/driver.sh inside
# a running agent container (e.g. Antigravity), so limit-reset always tests
# the Claude driver in the repo.
inner="$tmp/kestic-agent-inner.sh"
awk -v lib="$tmp/no-lib" '
    /^LIB=/ { print "LIB=" lib; replaced=1; next }
    { print }
    END { if (!replaced) exit 1 }
' "$here/kestic-agent-inner.sh" > "$inner"
chmod +x "$inner"
export KESTIC_AGENT_DRIVER_DIR="$here/agents/claude"
# Fake tmux: no session unless FAKE_PANE names a file with the pane's text, so
# the test never reads a real agent session (inside the agent's own container).
cat > "$tmp/bin/tmux" <<'FAKE'
#!/usr/bin/env bash
case "$1" in
    has-session) [[ -n "${FAKE_PANE:-}" ]] ;;
    capture-pane) [[ -n "${FAKE_PANE:-}" ]] && cat "$FAKE_PANE" ;;
    *) exit 1 ;;
esac
FAKE
chmod +x "$tmp/bin/tmux"
export KESTIC_AGENT_TOKEN_FILE="$HOME/gh-token"
printf '%s\n' "$TOKEN" | "$inner" store-token || fail "store-token: exit $?"
[[ "$(cat "$KESTIC_AGENT_TOKEN_FILE")" == "$TOKEN" ]] || fail "store-token: content"
[[ "$(stat -c %a "$KESTIC_AGENT_TOKEN_FILE")" == 400 ]] || fail "store-token: mode is not 0400"
printf '%s\n' ghs_Second | "$inner" store-token || fail "store-token, replace: exit $?"
[[ "$(cat "$KESTIC_AGENT_TOKEN_FILE")" == ghs_Second ]] || fail "store-token: not replaced"
if printf 'not a token\n' | "$inner" store-token 2>/dev/null; then fail "store-token: accepted garbage"; fi
if printf 'ghs_ok; rm -rf x\n' | "$inner" store-token 2>/dev/null; then fail "store-token: accepted garbage"; fi
[[ "$(cat "$KESTIC_AGENT_TOKEN_FILE")" == ghs_Second ]] || fail "store-token: garbage changed the file"
[[ "$("$inner" token-age)" =~ ^[0-9]+$ ]] || fail "token-age: not a number"
mkdir -p "$HOME/.kestic-agent"
: > "$HOME/.kestic-agent/issue"
printf '12x$(id)\n' > "$HOME/.kestic-agent/turn"
[[ "$("$inner" state)" == "none 0 12" ]] || fail "state: empty or odd files not sanitised: '$("$inner" state)'"

# limit-reset: the reset time of a usage limit at the end of the session, as the
# next such time after the turn started; 0 without one, and 0 for a time more
# than 5h15m ahead (an older message). Uses deterministic KESTIC_AGENT_NOW
# timestamps so midnight-UTC rollovers and boundary cases never depend on the
# host wall clock.
pane="$tmp/pane"
utc_epoch() {
    LC_ALL=C date -u -d "$1" +%s
}
check_limit_reset() {
    local label="$1" now_iso="$2" turn_iso="$3" expected="$4"
    local now_ep turn_ep got
    now_ep="$(utc_epoch "$now_iso")"
    turn_ep="$(utc_epoch "$turn_iso")"
    echo "$turn_ep" > "$HOME/.kestic-agent/turn"
    got="$(KESTIC_AGENT_NOW="$now_ep" FAKE_PANE="$pane" "$inner" limit-reset)"
    [[ "$got" == "$expected" ]] ||
        fail "limit-reset ($label): got '$got', expected '$expected'"
}

# Mid-day: single-line and wrapped across lines.
printf '%s\n' "● Agent finished" "  ⎿  You've hit your 5-hour limit · resets 3:00pm (UTC)" "" "❯ " > "$pane"
check_limit_reset "mid-day" "2026-12-01 14:00:00" "2026-12-01 12:00:00" "$(utc_epoch "2026-12-01 15:00:00")"
printf '%s\n' "● Agent failed: You've hit your      │ 233  assert" "5-hour limit · resets 3:00pm (UTC) (error type rate_limit)" "❯ " > "$pane"
check_limit_reset "mid-day wrapped" "2026-12-01 14:00:00" "2026-12-01 12:00:00" "$(utc_epoch "2026-12-01 15:00:00")"

# Midnight rollover: 23:30 UTC turn -> 00:30 UTC next day.
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 12:30am (UTC)" "❯ " > "$pane"
check_limit_reset "23:30->00:30 midnight rollover" "2026-12-01 23:45:00" "2026-12-01 23:30:00" "$(utc_epoch "2026-12-02 00:30:00")"

# 12:00am (midnight), minute-less 12am, and 12:00pm (noon).
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 12:00am (UTC)" "❯ " > "$pane"
check_limit_reset "12:00am" "2026-12-01 23:00:00" "2026-12-01 22:00:00" "$(utc_epoch "2026-12-02 00:00:00")"
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 12am (UTC)" "❯ " > "$pane"
check_limit_reset "12am without minutes" "2026-12-01 23:00:00" "2026-12-01 22:00:00" "$(utc_epoch "2026-12-02 00:00:00")"
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 12:00pm (UTC)" "❯ " > "$pane"
check_limit_reset "12:00pm" "2026-12-01 11:00:00" "2026-12-01 10:00:00" "$(utc_epoch "2026-12-01 12:00:00")"

# Leading-zero and invalid KESTIC_AGENT_NOW values must not cause octal errors or fall back to host time.
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 3:00pm (UTC)" "❯ " > "$pane"
echo "$(utc_epoch "2026-12-01 12:00:00")" > "$HOME/.kestic-agent/turn"
[[ "$(KESTIC_AGENT_NOW="08" FAKE_PANE="$pane" "$inner" limit-reset)" == 0 ]] ||
    fail "limit-reset: leading-zero KESTIC_AGENT_NOW=08 failed"
[[ "$(KESTIC_AGENT_NOW="abc" FAKE_PANE="$pane" "$inner" limit-reset)" == 0 ]] ||
    fail "limit-reset: invalid KESTIC_AGENT_NOW=abc not rejected"

# Stale message from before midnight when now is 02:05 UTC (turn 00:05 UTC, stale 11:55pm).
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 11:55pm (UTC)" "❯ " > "$pane"
check_limit_reset "02:05 UTC stale-across-midnight" "2026-12-02 02:05:00" "2026-12-02 00:05:00" "0"

# 5h15m acceptance threshold: +5h14m accepted, +5h16m rejected.
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 5:14pm (UTC)" "❯ " > "$pane"
check_limit_reset "+5h14m accepted" "2026-12-01 12:00:00" "2026-12-01 12:00:00" "$(utc_epoch "2026-12-01 17:14:00")"
printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 5:16pm (UTC)" "❯ " > "$pane"
check_limit_reset "+5h16m rejected" "2026-12-01 12:00:00" "2026-12-01 12:00:00" "0"

# Old message pushed out of the last 15 lines, odd time, and no session.
{ printf '%s\n' "  ⎿  You've hit your 5-hour limit · resets 4:10am (UTC)"; seq 20; } > "$pane"
check_limit_reset "old message" "2026-12-01 03:00:00" "2026-12-01 02:00:00" "0"
printf '%s\n' "  ⎿  You've hit your limit · resets \$(id)am (UTC)" > "$pane"
check_limit_reset "odd time" "2026-12-01 12:00:00" "2026-12-01 12:00:00" "0"
[[ "$(KESTIC_AGENT_NOW="$(utc_epoch "2026-12-01 12:00:00")" "$inner" limit-reset)" == 0 ]] ||
    fail "limit-reset: no session"

if ((failures > 0)); then
    echo "test-kestic-agent-token: $failures failure(s)" >&2
    exit 1
fi
echo "test-kestic-agent-token: ok"

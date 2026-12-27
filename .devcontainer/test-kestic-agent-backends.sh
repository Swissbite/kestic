#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause
#
# Tests the pluggable agent backend architecture (.devcontainer/agents/):
# backend discovery, build/run/volume/env wiring for claude, antigravity and
# an out-of-tree custom backend, running-container backend mismatch guard,
# strict validation, driver launch commands, Antigravity hooks, stale-idle
# nudge handling, real init-firewall.sh domain merging/validation, and AI
# attribution rejection in commit-msg.

set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
fail_log="$tmp/failures.log"
readonly fail_log
: > "$fail_log"

# Isolate all host state from the caller's real environment.
mkdir -p "$tmp/xdg"/{home,cfg,data,cache,state,run}
export HOME="$tmp/xdg/home" \
    XDG_CONFIG_HOME="$tmp/xdg/cfg" \
    XDG_DATA_HOME="$tmp/xdg/data" \
    XDG_CACHE_HOME="$tmp/xdg/cache" \
    XDG_STATE_HOME="$tmp/xdg/state" \
    XDG_RUNTIME_DIR="$tmp/xdg/run"

fail() {
    echo "FAIL: $*" >&2
    printf '1\n' >> "$fail_log"
}

mkdir -p "$tmp/bin"
openssl genrsa -out "$tmp/key.pem" 2048 2>/dev/null
cat > "$tmp/bin/podman" <<'FAKE'
#!/usr/bin/env bash
{ printf '%s\n' "$@"; echo ---; } >> "$FAKE_DIR/podman.log"
case "$1" in
    image)
        if [[ "$2" == exists ]]; then
            [[ "${FAKE_IMAGE_EXISTS:-true}" == true ]]
            exit $?
        fi ;;
    secret)
        [[ "$2" == inspect && "$3" == --showsecret ]] && cat "$FAKE_DIR/key.pem"
        exit 0 ;;
    container)
        fmt="$4"
        case "$fmt" in
            *State.Running*)
                if [[ -f "$FAKE_DIR/started" ]]; then echo true; else echo false; fi ;;
            *kestic.agent.backend*)
                printf '%s\n' "${FAKE_LABEL_BACKEND:-}" ;;
            *kestic.agent.volume*)
                printf '%s\n' "${FAKE_LABEL_VOLUME:-}" ;;
            *kestic.agent.readonly*)
                printf '%s\n' "${FAKE_LABEL_READONLY:-}" ;;
        esac ;;
    run)
        touch "$FAKE_DIR/started"
        echo "fake-cid" ;;
    exec)
        case "${@: -1}" in
            /run/kestic-agent/ready) exit 0 ;;
            token-age) echo 10 ;;
            store-token) cat >/dev/null ;;
            show-token) echo "ghs_FakeBackendTestToken" ;;
        esac ;;
    volume)
        exit 0 ;;
    build | tag | rm | stop | rmi) exit 0 ;;
esac
FAKE
cat > "$tmp/bin/curl" <<'FAKE'
#!/usr/bin/env bash
case "${@: -1}" in
    */installation) echo '{"id":4711}' ;;
    */access_tokens) echo '{"token":"ghs_FakeBackendTestToken"}' ;;
    */installation/token) ;;
esac
FAKE
chmod +x "$tmp/bin/podman" "$tmp/bin/curl"
export PATH="$tmp/bin:$PATH" FAKE_DIR="$tmp" KESTIC_AGENT_APP_ID=123456

# --- 1. Built-in backends list ------------------------------------------------
list_out="$("$here/kestic-agent.sh" backends)"
grep -q '^claude ' <<< "$list_out" || fail "backends: missing claude"
grep -q '^antigravity ' <<< "$list_out" || fail "backends: missing antigravity"
grep -q 'volume=-gemini' <<< "$list_out" || fail "backends: antigravity missing volume=-gemini"

# --- 2. Build & run wiring for claude and antigravity -------------------------
rm -f "$tmp/podman.log"
KESTIC_AGENT_BACKEND=antigravity AGY_VERSION=1.5.19 "$here/kestic-agent.sh" build >/dev/null \
    || fail "antigravity build failed"
grep -qx 'AGENT_BACKEND=antigravity' "$tmp/podman.log" || fail "antigravity build: AGENT_BACKEND arg missing"
grep -qx 'AGENT_VERSION=1.5.19' "$tmp/podman.log" || fail "antigravity build: AGY_VERSION not mapped to AGENT_VERSION"
grep -qx 'localhost/kestic-agent:antigravity' "$tmp/podman.log" || fail "antigravity build: wrong image tag"
! grep -qx 'localhost/kestic-agent:latest' "$tmp/podman.log" || fail "antigravity build: must not overwrite :latest"

rm -f "$tmp/podman.log"
KESTIC_AGENT_BACKEND=claude "$here/kestic-agent.sh" build >/dev/null || fail "claude build failed"
grep -qx 'AGENT_BACKEND=claude' "$tmp/podman.log" || fail "claude build: AGENT_BACKEND arg missing"
grep -qx 'localhost/kestic-agent:claude' "$tmp/podman.log" || fail "claude build: wrong image tag"
grep -qx 'localhost/kestic-agent:latest' "$tmp/podman.log" || fail "claude build: :latest alias missing"

# Start container with antigravity + model/effort/name overrides
rm -f "$tmp/started" "$tmp/podman.log"
KESTIC_AGENT_NAME=kestic-agent-agy KESTIC_AGENT_BACKEND=antigravity \
    KESTIC_AGENT_MODEL=gemini-4-carbon-high KESTIC_AGENT_EFFORT=high \
    "$here/kestic-agent.sh" start 99 m6 >/dev/null || fail "antigravity start failed"
grep -qx 'kestic-agent-agy-gemini:/home/kesticci/.gemini' "$tmp/podman.log" \
    || fail "antigravity start: wrong agent volume mount"
grep -qx 'kestic.agent.backend=antigravity' "$tmp/podman.log" \
    || fail "antigravity start: missing backend label"
grep -qx 'KESTIC_AGENT_MODEL=gemini-4-carbon-high' "$tmp/podman.log" \
    || fail "antigravity start: KESTIC_AGENT_MODEL not forwarded"
grep -qx 'KESTIC_AGENT_EFFORT=high' "$tmp/podman.log" \
    || fail "antigravity start: KESTIC_AGENT_EFFORT not forwarded"
grep -qx 'localhost/kestic-agent:antigravity' "$tmp/podman.log" \
    || fail "antigravity start: wrong image"

# Running-container backend mismatch must fail clearly
touch "$tmp/started"
if FAKE_LABEL_BACKEND=claude KESTIC_AGENT_BACKEND=antigravity "$here/kestic-agent.sh" start 99 m6 2>/dev/null; then
    fail "backend mismatch: allowed antigravity start on running claude container"
fi
if FAKE_LABEL_BACKEND="" KESTIC_AGENT_BACKEND=antigravity "$here/kestic-agent.sh" start 99 m6 2>/dev/null; then
    fail "backend mismatch: allowed antigravity start on unlabelled legacy container"
fi
FAKE_LABEL_BACKEND=antigravity KESTIC_AGENT_BACKEND=antigravity "$here/kestic-agent.sh" start 99 m6 >/dev/null \
    || fail "backend match: rejected matching running antigravity container"
rm -f "$tmp/started"

# Stop and clean on exited container honour container labels even without KESTIC_AGENT_BACKEND
rm -f "$tmp/podman.log"
stop_out="$(FAKE_LABEL_VOLUME=kestic-agent-2-gemini KESTIC_AGENT_NAME=kestic-agent-2 "$here/kestic-agent.sh" stop)"
grep -q 'kestic-agent-2-gemini' <<< "$stop_out" || fail "stop: ignored volume label on exited container: $stop_out"
rm -f "$tmp/podman.log"
FAKE_LABEL_BACKEND=antigravity FAKE_LABEL_VOLUME=kestic-agent-2-gemini \
    KESTIC_AGENT_NAME=kestic-agent-2 "$here/kestic-agent.sh" clean --yes >/dev/null || fail "clean exited antigravity failed"
grep -qx 'localhost/kestic-agent:antigravity' "$tmp/podman.log" || fail "clean: did not target labelled backend image"

rm -f "$tmp/podman.log"
KESTIC_AGENT_BACKEND=claude "$here/kestic-agent.sh" clean --yes >/dev/null || fail "clean claude failed"
grep -qx 'localhost/kestic-agent:latest' "$tmp/podman.log" || fail "clean claude: did not remove :latest alias"

# --- 3. External/custom backend (relative path + symlinked dir) ---------------
custom_real="$tmp/custom-real/custom-bot"
custom_dir="$tmp/custom-backends"
mkdir -p "$custom_real" "$custom_dir"
cat > "$custom_real/backend.conf" <<'EOF'
description=Custom Bot
volume_suffix=custom
volume_mount=/home/kesticci/.custom
version_arg=CUSTOM_BOT_VERSION
EOF
printf '#!/usr/bin/env bash\nexit 0\n' > "$custom_real/install.sh"
printf 'example.invalid\n' > "$custom_real/allowed-domains.txt"
cat > "$custom_real/driver.sh" <<'EOF'
AGENT_DISPLAY_NAME="Custom Bot"
agent_setup() { :; }
agent_login() { :; }
agent_launch_cmd() { AGENT_CMD=(custom-bot --mode "$1" --issue "$2" "$3"); }
agent_limit_reset() { echo 0; }
EOF
ln -s "$custom_real" "$custom_dir/custom-bot"

custom_list="$(cd "$tmp" && KESTIC_AGENT_BACKENDS_DIR=custom-backends "$here/kestic-agent.sh" backends)"
grep -q '^custom-bot .*volume=-custom' <<< "$custom_list" \
    || fail "custom backend: not discovered via relative KESTIC_AGENT_BACKENDS_DIR"

rm -f "$tmp/podman.log"
(cd "$tmp" && KESTIC_AGENT_BACKENDS_DIR=custom-backends KESTIC_AGENT_BACKEND=custom-bot CUSTOM_BOT_VERSION=0.9.1 \
    "$here/kestic-agent.sh" build >/dev/null) || fail "custom backend: build failed"
grep -qx 'AGENT_BACKEND=custom-bot' "$tmp/podman.log" || fail "custom backend: AGENT_BACKEND arg missing"
grep -qx 'AGENT_VERSION=0.9.1' "$tmp/podman.log" || fail "custom backend: CUSTOM_BOT_VERSION not mapped to AGENT_VERSION"
grep -qx 'localhost/kestic-agent:custom-bot' "$tmp/podman.log" || fail "custom backend: wrong image tag"

# --- 4. Validation rejects invalid backend names, container names & mounts ----
if KESTIC_AGENT_BACKEND='../escape' "$here/kestic-agent.sh" build 2>/dev/null; then
    fail "validation: accepted path traversal in KESTIC_AGENT_BACKEND"
fi
if KESTIC_AGENT_NAME='bad/name:ro' "$here/kestic-agent.sh" backends 2>/dev/null; then
    fail "validation: accepted / and : in KESTIC_AGENT_NAME"
fi
for bad_mount in "/etc/evil" "/home/kesticci/." "/home/kesticci/kestic" "/home/kesticci/.kestic-agent" "/home/kesticci/.foo/"; do
    rm -rf "$custom_dir/bad-mount"
    mkdir -p "$custom_dir/bad-mount"
    printf 'description=Bad\nvolume_suffix=bad\nvolume_mount=%s\n' "$bad_mount" > "$custom_dir/bad-mount/backend.conf"
    touch "$custom_dir/bad-mount/install.sh" "$custom_dir/bad-mount/driver.sh" "$custom_dir/bad-mount/allowed-domains.txt"
    if KESTIC_AGENT_BACKENDS_DIR="$custom_dir" KESTIC_AGENT_BACKEND=bad-mount "$here/kestic-agent.sh" build 2>/dev/null; then
        fail "validation: accepted forbidden volume_mount '$bad_mount'"
    fi
done
rm -rf "$custom_dir/bad-ver"
mkdir -p "$custom_dir/bad-ver"
printf 'description=BadVer\nvolume_suffix=bv\nvolume_mount=/home/kesticci/.bv\nversion_arg=123_BAD\n' > "$custom_dir/bad-ver/backend.conf"
touch "$custom_dir/bad-ver/install.sh" "$custom_dir/bad-ver/driver.sh" "$custom_dir/bad-ver/allowed-domains.txt"
if KESTIC_AGENT_BACKENDS_DIR="$custom_dir" KESTIC_AGENT_BACKEND=bad-ver "$here/kestic-agent.sh" build 2>/dev/null; then
    fail "validation: accepted leading-digit version_arg"
fi

# --- 5. Driver unit tests: claude and antigravity -----------------------------
(
    export HOME="$tmp/home-claude" REPO_DIR="$tmp/home-claude/kestic" HOSTNAME="test-box"
    # Inside an agent container CLAUDE_CONFIG_DIR points at the real configuration.
    unset CLAUDE_CONFIG_DIR
    AGENT_DIR="$here/agents/claude"
    # shellcheck source=/dev/null
    source "$AGENT_DIR/driver.sh"
    agent_setup
    [[ "$(jq -r .skipDangerousModePermissionPrompt "$HOME/.claude/settings.json")" == true ]] \
        || fail "claude driver: skipDangerousModePermissionPrompt not set"
    KESTIC_AGENT_MODEL=opus KESTIC_AGENT_EFFORT=high agent_launch_cmd start 42 "hello"
    [[ "${AGENT_CMD[0]}" == claude ]] || fail "claude driver: wrong binary"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '--remote-control' || fail "claude driver: missing --remote-control"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx 'test-box #42' || fail "claude driver: missing remote-control label"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx 'opus' || fail "claude driver: missing model"
    [[ "${AGENT_CMD[3]}" == "$AGENT_DIR/settings.json" ]] || fail "claude driver: image settings not used by default"
    KESTIC_AGENT_COMPACT_WINDOW=300000 agent_launch_cmd start 42 "hello"
    [[ "$(jq -r .autoCompactWindow "${AGENT_CMD[3]}")" == 300000 ]] \
        || fail "claude driver: KESTIC_AGENT_COMPACT_WINDOW not applied"
    [[ "$(jq -r .effortLevel "${AGENT_CMD[3]}")" == "$(jq -r .effortLevel "$AGENT_DIR/settings.json")" ]] \
        || fail "claude driver: compact window override lost the other settings"
    if KESTIC_AGENT_COMPACT_WINDOW='1;x' agent_launch_cmd start 42 "hello" 2>/dev/null; then
        fail "claude driver: accepted a non-numeric compact window"
    fi
    KESTIC_AGENT_REMOTE_CONTROL=0 agent_launch_cmd resume 42 "again"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '--continue' || fail "claude driver: resume missing --continue"
    ! printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '--remote-control' || fail "claude driver: REMOTE_CONTROL=0 ignored"
)

(
    export HOME="$tmp/home-agy" REPO_DIR="$tmp/home-agy/kestic" HOSTNAME="test-box"
    mkdir -p "$HOME/.gemini/config" "$HOME/.config/antigravity"
    echo '{"other-hook":{"Stop":[]}}' > "$HOME/.gemini/config/hooks.json"
    AGENT_DIR="$here/agents/antigravity"
    # shellcheck source=/dev/null
    source "$AGENT_DIR/driver.sh"
    agent_setup
    [[ -L "$HOME/.config/antigravity" ]] || fail "antigravity driver: empty dir not replaced with auth symlink"
    [[ "$(readlink "$HOME/.config/antigravity")" == "$HOME/.gemini/antigravity-auth" ]] \
        || fail "antigravity driver: auth symlink target wrong"
    [[ "$(jq -r --arg d "$REPO_DIR" '.trustedWorkspaces | index($d) != null' "$HOME/.gemini/antigravity-cli/settings.json")" == true ]] \
        || fail "antigravity driver: workspace not pre-trusted"
    [[ "$(jq -r 'has("kestic-agent") and has("other-hook")' "$HOME/.gemini/config/hooks.json")" == true ]] \
        || fail "antigravity driver: hooks.json merge lost existing hook or omitted kestic-agent"

    KESTIC_AGENT_MODEL=gemini-4-neon-high KESTIC_AGENT_EFFORT=high agent_launch_cmd start 55 "work"
    [[ "${AGENT_CMD[0]}" == agy ]] || fail "antigravity driver: wrong binary"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '--dangerously-skip-permissions' || fail "antigravity driver: missing bypass flag"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '--remote-control' || fail "antigravity driver: missing --remote-control"
    ! printf '%s\n' "${AGENT_CMD[@]}" | grep -qx 'test-box #55' || fail "antigravity driver: --remote-control must not take title arg"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx 'gemini-4-neon-high' || fail "antigravity driver: missing model"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '-i' || fail "antigravity driver: missing -i flag"

    KESTIC_AGENT_REMOTE_CONTROL=0 agent_launch_cmd resume 55 "continue"
    printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '--continue' || fail "antigravity driver: resume missing --continue"
    ! printf '%s\n' "${AGENT_CMD[@]}" | grep -qx -- '--remote-control' || fail "antigravity driver: REMOTE_CONTROL=0 ignored"
    [[ "$(agent_limit_reset 100 "anything")" == 0 ]] || fail "antigravity driver: limit_reset should return 0"

    # agent_post_start: skips paste when PreInvocation created $STATE_DIR/invoked;
    # pastes prompt via tmux load-buffer/paste-buffer when neither invoked nor idle appeared.
    agy_state="$tmp/agy-post-start"
    agy_tmux_log="$tmp/agy-tmux.log"
    mkdir -p "$agy_state" "$tmp/agy-bin"
    cat > "$tmp/agy-bin/tmux" <<'FAKE'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FAKE_TMUX_LOG"
case "$1" in
    list-panes) echo "${FAKE_PANE_DEAD:-0}" ;;
    load-buffer) cat > "$FAKE_TMUX_BUF" ;;
esac
exit 0
FAKE
    chmod +x "$tmp/agy-bin/tmux"
    set +e
    (
        set -euo pipefail
        export PATH="$tmp/agy-bin:$PATH" STATE_DIR="$agy_state" SESSION="agent" \
            KESTIC_AGENT_REMOTE_CONTROL=1 KESTIC_AGENT_PROMPT_WAIT=1 KESTIC_AGENT_PROMPT_POLL=1 \
            FAKE_TMUX_LOG="$agy_tmux_log" FAKE_TMUX_BUF="$tmp/agy-tmux.buf"
        : > "$agy_tmux_log"
        touch "$agy_state/invoked"
        agent_post_start start 55 "hello world"
        ! grep -q 'load-buffer\|paste-buffer\|send-keys' "$agy_tmux_log" \
            || fail "antigravity driver: post_start pasted even though invoked existed"
        rm -f "$agy_state/invoked" "$tmp/agy-tmux.buf"
        : > "$agy_tmux_log"
        FAKE_PANE_DEAD=1 agent_post_start start 55 "hello world"
        ! grep -q 'load-buffer\|paste-buffer\|send-keys' "$agy_tmux_log" \
            || fail "antigravity driver: post_start pasted into a dead pane"
        rm -f "$tmp/agy-tmux.buf"
        : > "$agy_tmux_log"
        agent_post_start start 55 "hello world"
        grep -qx 'load-buffer -b kestic-init -' "$agy_tmux_log" || fail "antigravity driver: post_start did not call tmux load-buffer"
        grep -qx 'paste-buffer -p -d -b kestic-init -t agent' "$agy_tmux_log" || fail "antigravity driver: post_start did not call tmux paste-buffer"
        grep -qx 'send-keys -t agent Enter' "$agy_tmux_log" || fail "antigravity driver: post_start did not press Enter"
        [[ "$(cat "$tmp/agy-tmux.buf")" == "hello world" ]] || fail "antigravity driver: pasted prompt mismatch"
        cat > "$tmp/agy-bin/tmux" <<'FAKE'
#!/usr/bin/env bash
case "$1" in
    list-panes) echo 0 ;;
    send-keys) exit 1 ;;
esac
exit 0
FAKE
        chmod +x "$tmp/agy-bin/tmux"
        agent_post_start start 55 "hello world" || fail "antigravity driver: post_start failed when send-keys failed"
    )
    post_start_rc=$?
    set -e
    if ((post_start_rc != 0)); then
        fail "antigravity driver: agent_post_start subshell aborted (rc=$post_start_rc)"
    fi
)

# --- 6. Antigravity hook.sh + stale-idle nudge turn advancement ---------------
export HOME="$tmp/home-hook"
mkdir -p "$HOME/.kestic-agent"
export KESTIC_AGENT_BIN="$here/kestic-agent-inner.sh" KESTIC_AGENT_DRIVER_DIR="$here/agents/antigravity"
# First PreInvocation with no turn file yet creates turn and invoked marker
out="$(printf '{"invocationNum":1}\n' | "$here/agents/antigravity/hook.sh" pre-invocation)"
[[ "$out" == '{}' ]] || fail "antigravity hook pre-invocation(first): expected {}, got '$out'"
[[ -s "$HOME/.kestic-agent/turn" ]] || fail "antigravity hook pre-invocation(first): did not create turn"
[[ -s "$HOME/.kestic-agent/invoked" ]] || fail "antigravity hook pre-invocation(first): did not create invoked marker"
echo 1000 > "$HOME/.kestic-agent/turn"
# Busy mid-turn: PreInvocation must NOT advance turn timestamp
out="$(printf '{"invocationNum":2}\n' | "$here/agents/antigravity/hook.sh" pre-invocation)"
[[ "$out" == '{}' ]] || fail "antigravity hook pre-invocation: expected {}, got '$out'"
[[ "$(cat "$HOME/.kestic-agent/turn")" == 1000 ]] || fail "antigravity hook pre-invocation: overwrote turn mid-turn"
# Stop with fullyIdle=false: must stay busy
out="$(printf '{"fullyIdle":false}\n' | "$here/agents/antigravity/hook.sh" stop)"
[[ "$out" == '{"decision":"allow"}' ]] || fail "antigravity hook stop(busy): unexpected output '$out'"
[[ ! -e "$HOME/.kestic-agent/idle" ]] || fail "antigravity hook stop(fullyIdle=false): marked idle prematurely"
# Stop with missing fullyIdle defaults to idle
out="$(printf '{}\n' | "$here/agents/antigravity/hook.sh" stop)"
[[ "$out" == '{"decision":"allow"}' ]] || fail "antigravity hook stop(default): unexpected output '$out'"
[[ -e "$HOME/.kestic-agent/idle" ]] || fail "antigravity hook stop(missing fullyIdle): did not mark idle"
# Next PreInvocation after idle: starts new turn and clears idle
out="$(printf '{"invocationNum":1}\n' | "$here/agents/antigravity/hook.sh" pre-invocation)"
[[ "$out" == '{}' ]] || fail "antigravity hook pre-invocation(after idle): unexpected output '$out'"
[[ ! -e "$HOME/.kestic-agent/idle" ]] || fail "antigravity hook pre-invocation(after idle): did not clear idle"
[[ "$(cat "$HOME/.kestic-agent/turn")" -gt 1000 ]] || fail "antigravity hook pre-invocation(after idle): did not update turn"

# Stale-idle nudge (no idle file, window_activity older than STALE_AFTER) advances turn
cat > "$tmp/bin/tmux" <<'FAKE'
#!/usr/bin/env bash
case "$1" in
    has-session) exit 0 ;;
    list-panes) echo 0 ;;
    display-message) echo 1000 ;;
    send-keys) exit 0 ;;
    *) exit 1 ;;
esac
FAKE
chmod +x "$tmp/bin/tmux"
echo 1000 > "$HOME/.kestic-agent/turn"
rm -f "$HOME/.kestic-agent/idle"
"$here/kestic-agent-inner.sh" nudge "please continue" || fail "nudge on stale-idle failed"
[[ "$(cat "$HOME/.kestic-agent/turn")" -gt 1000 ]] || fail "nudge on stale-idle: did not advance turn timestamp"

# --- 7. Real init-firewall.sh domain merging & strict validation --------------
fw_agy="$tmp/fw-agy"
fw_claude="$tmp/fw-claude"
fw_bad="$tmp/fw-bad"
mkdir -p "$fw_agy/agent" "$fw_claude/agent" "$fw_bad/agent"
cp "$here/allowed-domains.txt" "$fw_agy/"
cp "$here/agents/antigravity/allowed-domains.txt" "$fw_agy/agent/"
cp "$here/allowed-domains.txt" "$fw_claude/"
cp "$here/agents/claude/allowed-domains.txt" "$fw_claude/agent/"
cp "$here/allowed-domains.txt" "$fw_bad/"

agy_domains="$("$here/init-firewall.sh" --print-domains "$fw_agy")"
grep -qx 'github.com' <<< "$agy_domains" || fail "firewall(antigravity): missing shared github.com"
grep -qx 'antigravity.google' <<< "$agy_domains" || fail "firewall(antigravity): missing antigravity.google"
grep -qx 'daily-cloudcode-pa.googleapis.com' <<< "$agy_domains" || fail "firewall(antigravity): missing daily-cloudcode-pa.googleapis.com"
! grep -qx 'anthropic.com' <<< "$agy_domains" || fail "firewall(antigravity): must not include anthropic.com"
! grep -qx 'google.com' <<< "$agy_domains" || fail "firewall(antigravity): must not wildcard apex google.com"
! grep -qx 'googleapis.com' <<< "$agy_domains" || fail "firewall(antigravity): must not wildcard apex googleapis.com"

claude_domains="$("$here/init-firewall.sh" --print-domains "$fw_claude")"
grep -qx 'github.com' <<< "$claude_domains" || fail "firewall(claude): missing shared github.com"
grep -qx 'anthropic.com' <<< "$claude_domains" || fail "firewall(claude): missing anthropic.com"
! grep -qx 'antigravity.google' <<< "$claude_domains" || fail "firewall(claude): must not include antigravity.google"

for bad_domain in "." ".." "-bad.example" ".leading.dot" "no-tld"; do
    printf '%s\n' "$bad_domain" > "$fw_bad/agent/allowed-domains.txt"
    if "$here/init-firewall.sh" --print-domains "$fw_bad" >/dev/null 2>&1; then
        fail "firewall validation: accepted invalid domain '$bad_domain'"
    fi
done

# --- 8. commit-msg hook rejects AI attribution and session links ---------------
msg="$tmp/commit-msg.txt"
printf 'feat: test\n\nCo-Authored-By: Antigravity <noreply@antigravity.google>\n' > "$msg"
if "$here/git-hooks/commit-msg" "$msg" 2>/dev/null; then
    fail "commit-msg: did not reject Antigravity Co-Authored-By"
fi
printf 'feat: test\n\nGenerated with Antigravity\n' > "$msg"
if "$here/git-hooks/commit-msg" "$msg" 2>/dev/null; then
    fail "commit-msg: did not reject Generated with Antigravity"
fi
printf 'feat: test\n\nClaude-Session: https://claude.ai/code/session_EXAMPLE\n' > "$msg"
if "$here/git-hooks/commit-msg" "$msg" 2>/dev/null; then
    fail "commit-msg: did not reject a Claude-Session line"
fi
printf 'feat: test\n\nSee https://claude.ai/code/session_EXAMPLE for the log.\n' > "$msg"
if "$here/git-hooks/commit-msg" "$msg" 2>/dev/null; then
    fail "commit-msg: did not reject a claude.ai/code link"
fi
printf 'feat: normal commit without attribution\n' > "$msg"
"$here/git-hooks/commit-msg" "$msg" || fail "commit-msg: rejected normal commit"

# --- 9. CI_IMAGE default tag consistency & wanted_tag formula (#807) --------
repo_root="$(cd -- "$here/.." && pwd)"
cf_tag="$(sed -n 's/^ARG CI_IMAGE=ghcr\.io\/swissbite\/kestic-ci:\([0-9a-f]\{16\}\)$/\1/p' "$here/Containerfile")"
dj_tag="$(sed -n 's/.*"ghcr\.io\/swissbite\/kestic-ci:\${localEnv:KESTIC_CI_IMAGE_TAG:\([0-9a-f]\{16\}\)}".*/\1/p' "$here/devcontainer.json")"
if [[ -z "$cf_tag" || "$cf_tag" != "$dj_tag" ]]; then
    fail "CI_IMAGE default tag mismatch: Containerfile='$cf_tag' devcontainer.json='$dj_tag'"
fi
inner_tmp="$tmp/inner-check"
mkdir -p "$inner_tmp/outside" "$inner_tmp/repo/.github/ci-image" "$inner_tmp/repo/scripts"
git -C "$inner_tmp/repo" init -q -b main
git -C "$inner_tmp/repo" config user.name "Test"
git -C "$inner_tmp/repo" config user.email "test@example.com"
cp "$repo_root/.github/ci-image/Dockerfile" "$inner_tmp/repo/.github/ci-image/Dockerfile"
cp "$repo_root/scripts/bootstrap.sh" "$inner_tmp/repo/scripts/bootstrap.sh"
cp "$repo_root/.github/ci-image/tag.sh" "$inner_tmp/repo/.github/ci-image/tag.sh"
git -C "$inner_tmp/repo" add .github/ci-image/Dockerfile scripts/bootstrap.sh
git -C "$inner_tmp/repo" commit -q -m "base"
git -C "$inner_tmp/repo" update-ref refs/remotes/origin/main HEAD
expected_main_tag="$("$inner_tmp/repo/.github/ci-image/tag.sh" origin/main)"
git -C "$inner_tmp/repo" checkout -q -b topic
printf '# diverge from origin/main\n' >> "$inner_tmp/repo/scripts/bootstrap.sh"
git -C "$inner_tmp/repo" commit -q -am "diverge"

wanted_block="$(sed -n '/^[[:space:]]*if \[\[ -x "\$REPO_DIR\/\.github\/ci-image\/tag\.sh" \]\]/,/^[[:space:]]*fi$/p' "$here/kestic-agent-inner.sh")"
if [[ -z "$wanted_block" ]]; then
    fail "kestic-agent-inner.sh: missing wanted_tag block"
else
    actual_wanted="$(
        cd "$inner_tmp/outside"
        REPO_DIR="$inner_tmp/repo"
        wanted_tag=""
        eval "$wanted_block"
        printf '%s' "$wanted_tag"
    )"
    if [[ "$actual_wanted" != "$expected_main_tag" ]]; then
        fail "kestic-agent-inner.sh wanted_tag='$actual_wanted', expected '$expected_main_tag' (tag.sh origin/main)"
    fi
fi

# --- 10. Read-only review mode (#847) ----------------------------------------
if KESTIC_AGENT_NAME=kestic-review-42 "$here/kestic-agent.sh" review not-a-number next-release 2>/dev/null; then
    fail "review: accepted non-numeric PR number"
fi

rm -f "$tmp/started" "$tmp/podman.log"
KESTIC_AGENT_NAME=kestic-review-42 KESTIC_AGENT_BACKEND=antigravity \
    "$here/kestic-agent.sh" review 42 next-release >/dev/null || fail "review: fresh container launch failed"
grep -qx 'kestic.agent.readonly=true' "$tmp/podman.log" \
    || fail "review: missing kestic.agent.readonly=true label"
grep -qx 'KESTIC_AGENT_READONLY=1' "$tmp/podman.log" \
    || fail "review: KESTIC_AGENT_READONLY=1 not forwarded to podman run/exec"
run_ro_count="$(grep -cx 'KESTIC_AGENT_READONLY=1' "$tmp/podman.log" || true)"
[[ "$run_ro_count" -ge 2 ]] \
    || fail "review: expected KESTIC_AGENT_READONLY=1 on both podman run and podman exec (got $run_ro_count)"
grep -qx 'review' "$tmp/podman.log" \
    || fail "review: did not invoke kestic-agent review"

touch "$tmp/started"
if FAKE_LABEL_BACKEND=antigravity FAKE_LABEL_READONLY=false \
    KESTIC_AGENT_NAME=kestic-review-42 KESTIC_AGENT_BACKEND=antigravity \
    "$here/kestic-agent.sh" review 42 next-release 2>/dev/null; then
    fail "review: allowed reusing a running non-readonly container"
fi
if FAKE_LABEL_BACKEND=antigravity FAKE_LABEL_READONLY=true \
    KESTIC_AGENT_NAME=kestic-review-42 KESTIC_AGENT_BACKEND=antigravity \
    "$here/kestic-agent.sh" start 42 next-release 2>/dev/null; then
    fail "start: allowed reusing a running readonly review container"
fi
FAKE_LABEL_BACKEND=antigravity FAKE_LABEL_READONLY=true \
    KESTIC_AGENT_NAME=kestic-review-42 KESTIC_AGENT_BACKEND=antigravity \
    "$here/kestic-agent.sh" review 42 next-release >/dev/null \
    || fail "review: rejected matching running readonly container"
rm -f "$tmp/podman.log"
FAKE_LABEL_BACKEND=antigravity FAKE_LABEL_READONLY=true \
    KESTIC_AGENT_NAME=kestic-review-42 KESTIC_AGENT_BACKEND=antigravity \
    "$here/kestic-agent.sh" exec true >/dev/null \
    || fail "exec: rejected running readonly container"
grep -qx 'KESTIC_AGENT_READONLY=1' "$tmp/podman.log" \
    || fail "exec: did not forward KESTIC_AGENT_READONLY=1 on readonly container"
rm -f "$tmp/started"

# pre-push hook blocks all pushes when KESTIC_AGENT_READONLY=1 or true
for ref in refs/heads/agent/issue-42 refs/tags/v1.0.0 refs/heads/main; do
    if printf 'local sha %s remote\n' "$ref" | KESTIC_AGENT_READONLY=1 "$here/git-hooks/pre-push" 2>/dev/null; then
        fail "pre-push: allowed push to $ref under KESTIC_AGENT_READONLY=1"
    fi
done
if printf 'local sha refs/heads/agent/issue-42 remote\n' | KESTIC_AGENT_READONLY=true "$here/git-hooks/pre-push" 2>/dev/null; then
    fail "pre-push: allowed push under KESTIC_AGENT_READONLY=true"
fi
if printf 'local sha refs/heads/agent/issue-42 remote\n' | env -u KESTIC_AGENT_READONLY "$here/git-hooks/pre-push" 2>/dev/null; then
    :
else
    fail "pre-push: blocked normal branch push without KESTIC_AGENT_READONLY"
fi
if printf 'local sha refs/heads/main remote\n' | env -u KESTIC_AGENT_READONLY "$here/git-hooks/pre-push" 2>/dev/null; then
    fail "pre-push: allowed push to main without KESTIC_AGENT_READONLY"
fi

# kestic-agent-inner.sh review passes -e KESTIC_AGENT_READONLY=1, does not PATCH or write state/issue
review_inner_tmp="$tmp/review-inner"
mkdir -p "$review_inner_tmp/bin" "$review_inner_tmp/home/.kestic-agent" "$review_inner_tmp/driver"
cat > "$review_inner_tmp/driver/driver.sh" <<'DRV'
AGENT_DISPLAY_NAME="Fake"
agent_setup() { :; }
agent_login() { :; }
agent_launch_cmd() { AGENT_CMD=(fake-agent "$1" "$2" "$3"); }
agent_limit_reset() { echo 0; }
DRV
cat > "$review_inner_tmp/bin/tmux" <<'TMUX'
#!/usr/bin/env bash
printf '%s\n' "$@" >> "$REVIEW_TEST_LOG/tmux.log"
case "$1" in
    has-session) exit 1 ;;
    *) exit 0 ;;
esac
TMUX
cat > "$review_inner_tmp/bin/gh" <<'GH'
#!/usr/bin/env bash
printf '%s\n' "$@" >> "$REVIEW_TEST_LOG/gh.log"
exit 0
GH
chmod +x "$review_inner_tmp/bin/tmux" "$review_inner_tmp/bin/gh"
printf 'ghs_FakeReviewToken\n' > "$review_inner_tmp/token"
cat > "$review_inner_tmp/run.sh" <<'RUN'
#!/usr/bin/env bash
set -euo pipefail
source_script="$1"
# Override setup() to avoid network/git clone in unit test
body="$(sed 's/^        setup$/        :/' "$source_script")"
bash -c "$body" -- review 42 next-release
RUN
chmod +x "$review_inner_tmp/run.sh"
REVIEW_TEST_LOG="$review_inner_tmp" HOME="$review_inner_tmp/home" \
    PATH="$review_inner_tmp/bin:$PATH" \
    WT_TARGET=/sentinel/leak \
    HEAD_OID=/sentinel/head \
    BASE_OID=/sentinel/base \
    REPO_ROOT=/sentinel/root \
    KESTIC_AGENT_DRIVER_DIR="$review_inner_tmp/driver" \
    KESTIC_AGENT_TOKEN_FILE="$review_inner_tmp/token" \
    "$review_inner_tmp/run.sh" "$here/kestic-agent-inner.sh" >/dev/null \
    || fail "kestic-agent-inner.sh review failed"
grep -qx 'KESTIC_AGENT_READONLY=1' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: missing -e KESTIC_AGENT_READONLY=1 in tmux new-session"
if [[ -e "$review_inner_tmp/home/.kestic-agent/issue" ]]; then
    fail "kestic-agent-inner.sh review: must not write PR number to STATE_DIR/issue"
fi
if [[ -e "$review_inner_tmp/gh.log" ]] && grep -q 'PATCH' "$review_inner_tmp/gh.log"; then
    fail "kestic-agent-inner.sh review: must not PATCH issue status"
fi
grep -qF 'number,state,baseRefName,headRefName,headRefOid,isCrossRepository' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing gh pr view --json field list"
grep -qF 'HEAD_OID="$(gh pr view 42 --json headRefOid --jq .headRefOid)"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing HEAD_OID pinning"
grep -qF '`state` is not `OPEN`' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing OPEN state guard"
grep -qF '`baseRefName` is not `next-release`' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing baseRefName guard for next-release"
grep -q '+pull/42/head:refs/remotes/origin/pr/42' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing explicit forced PR fetch refspec"
grep -qF 'BASE_OID="$(git rev-parse "origin/next-release")"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing BASE_OID pinning for next-release"
grep -qF '[[ "$(git rev-parse "origin/pr/42")" == "$HEAD_OID" ]]' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing HEAD_OID verification after git fetch"
grep -qF 'REPO_ROOT="$PWD"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing REPO_ROOT capture before trap"
grep -qF 'git worktree add --detach "$WT" "$HEAD_OID"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing detached worktree checkout of HEAD_OID"
grep -q 'kestic-agent thread <issue> 42' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing kestic-agent thread <issue> <pr> args"
grep -q '{{PASS}}' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt should reference {{PASS}}"
grep -q 'git fetch origin' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing git fetch origin"
grep -q '+refs/heads/next-release:refs/remotes/origin/next-release' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing explicit forced base fetch refspec"
grep -qF 'git show "$BASE_OID:scripts/review-dossier.sh" > "$DOSSIER_SCRIPT"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing pinned BASE_OID review-dossier.sh resolution"
grep -qF '[[ -s "$DOSSIER_SCRIPT" ]]' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing non-empty DOSSIER_SCRIPT check"
grep -qF 'bash "$DOSSIER_SCRIPT" --repo "$WT" "$BASE_OID...$HEAD_OID"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing markdown dossier invocation with --repo \$WT"
grep -qF 'bash "$DOSSIER_SCRIPT" --repo "$WT" --json "$BASE_OID...$HEAD_OID"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing --json dossier invocation with --repo \$WT"
grep -qF 'git show "$BASE_OID:.agents/skills/kestic-milestone-autonomy/prompts/<file>.md"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing pinned BASE_OID prompts resolution"
grep -qF 'Re-check `headRefOid`' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing headRefOid re-check after Pass 4"
if grep -qF 'origin/next-release...$HEAD_OID' "$review_inner_tmp/tmux.log"; then
    fail "kestic-agent-inner.sh review: prompt must not pass unpinned origin/next-release...\$HEAD_OID to review-dossier.sh"
fi
if grep -qF 'origin/next-release:scripts/review-dossier.sh' "$review_inner_tmp/tmux.log"; then
    fail "kestic-agent-inner.sh review: prompt must use pinned \$BASE_OID for review-dossier.sh"
fi
if grep -qF 'origin/next-release:.agents/skills/kestic-milestone-autonomy/prompts/' "$review_inner_tmp/tmux.log"; then
    fail "kestic-agent-inner.sh review: prompt must use pinned \$BASE_OID for review prompts"
fi
grep -q 'CARGO_TARGET_DIR=/home/kesticci/kestic/target' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing warm CARGO_TARGET_DIR reuse"
grep -qF 'CARGO_TARGET_DIR="${WT_TARGET:-/home/kesticci/kestic/target}"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing CARGO_TARGET_DIR fallback expression"
grep -qF 'realpath -m -- "$WT_TARGET"' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing canonicalized realpath guard for \$WT_TARGET"
grep -qF 'if [[ "$_p" == /tmp/?* ]]; then rm -rf -- "$_p"; fi' "$review_inner_tmp/tmux.log" \
    || fail "kestic-agent-inner.sh review: prompt missing /tmp/?* guard for \$WT_TARGET"
if grep -q '/sentinel/' "$review_inner_tmp/tmux.log"; then
    fail "kestic-agent-inner.sh review: caller sentinel env var leaked into unescaped heredoc"
fi
if grep -qE 'rm -rf( --)? ("\$WT_TARGET"|\$WT_TARGET)' "$review_inner_tmp/tmux.log"; then
    fail "kestic-agent-inner.sh review: prompt must not unconditionally rm -rf \$WT_TARGET"
fi
if grep -qF 'rm -rf /home/kesticci/kestic/target' "$review_inner_tmp/tmux.log"; then
    fail "kestic-agent-inner.sh review: prompt must never delete /home/kesticci/kestic/target"
fi

# Verify dynamic $base substitution for default `main` and slash branch `release/1.0`
for base_case in main release/1.0; do
    base_dir="$review_inner_tmp/case-${base_case//\//-}"
    mkdir -p "$base_dir/home/.kestic-agent"
    if [[ "$base_case" == main ]]; then
        base_args=(review 42)
    else
        base_args=(review 42 "$base_case")
    fi
    REVIEW_TEST_LOG="$base_dir" HOME="$base_dir/home" \
        PATH="$review_inner_tmp/bin:$PATH" \
        KESTIC_AGENT_DRIVER_DIR="$review_inner_tmp/driver" \
        KESTIC_AGENT_TOKEN_FILE="$review_inner_tmp/token" \
        bash -c 'body="$(sed "s/^        setup$/        :/" "$1")"; shift; bash -c "$body" -- "$@"' \
        _ "$here/kestic-agent-inner.sh" "${base_args[@]}" >/dev/null \
        || fail "kestic-agent-inner.sh ${base_args[*]} failed"
    grep -qF 'number,state,baseRefName' "$base_dir/tmux.log" \
        || fail "kestic-agent-inner.sh ${base_args[*]}: missing number,state,baseRefName field list"
    grep -qF '`state` is not `OPEN`' "$base_dir/tmux.log" \
        || fail "kestic-agent-inner.sh ${base_args[*]}: missing OPEN state guard"
    grep -qF "\`baseRefName\` is not \`${base_case}\`" "$base_dir/tmux.log" \
        || fail "kestic-agent-inner.sh ${base_args[*]}: missing baseRefName guard for ${base_case}"
    grep -qF "+refs/heads/${base_case}:refs/remotes/origin/${base_case}" "$base_dir/tmux.log" \
        || fail "kestic-agent-inner.sh ${base_args[*]}: missing forced base fetch refspec for ${base_case}"
    grep -qF "BASE_OID=\"\$(git rev-parse \"origin/${base_case}\")\"" "$base_dir/tmux.log" \
        || fail "kestic-agent-inner.sh ${base_args[*]}: missing BASE_OID pinning for origin/${base_case}"
    grep -qF 'git show "$BASE_OID:scripts/review-dossier.sh" > "$DOSSIER_SCRIPT"' "$base_dir/tmux.log" \
        || fail "kestic-agent-inner.sh ${base_args[*]}: missing pinned BASE_OID review-dossier.sh resolution"
    grep -qF 'git show "$BASE_OID:.agents/skills/kestic-milestone-autonomy/prompts/<file>.md"' "$base_dir/tmux.log" \
        || fail "kestic-agent-inner.sh ${base_args[*]}: missing pinned BASE_OID prompts resolution"
    if grep -qF 'origin/next-release' "$base_dir/tmux.log"; then
        fail "kestic-agent-inner.sh ${base_args[*]}: hardcoded origin/next-release leaked into $base_case prompt"
    fi
done

# Verify base_branch rejects invalid ref tokens with explicit stderr message
mkdir -p "$review_inner_tmp/bad"
for bad_base in 'foo..bar' 'foo//bar' 'foo/' 'foo.lock' 'foo.lock/bar' 'foo.' 'foo/.bar' 'foo/.hidden' 'foo/bar.' 'foo/.'; do
    bad_err="$review_inner_tmp/bad/err"
    if REVIEW_TEST_LOG="$review_inner_tmp/bad" HOME="$review_inner_tmp/home" \
        PATH="$review_inner_tmp/bin:$PATH" \
        KESTIC_AGENT_DRIVER_DIR="$review_inner_tmp/driver" \
        KESTIC_AGENT_TOKEN_FILE="$review_inner_tmp/token" \
        bash -c 'body="$(sed "s/^        setup$/        :/" "$1")"; shift; bash -c "$body" -- "$@"' \
        _ "$here/kestic-agent-inner.sh" review 42 "$bad_base" >/dev/null 2>"$bad_err"; then
        fail "kestic-agent-inner.sh review: accepted invalid base branch '$bad_base'"
    elif ! grep -qF "invalid base branch: $bad_base" "$bad_err"; then
        fail "kestic-agent-inner.sh review: unexpected error for '$bad_base': $(cat "$bad_err")"
    fi
done

# Verify guarded trap logic under bash -euo pipefail in an isolated tempdir with stubbed git and rm
# (run assertions in current shell so fail() always increments failures)
trap_check_line="$(grep -oE "trap 'cd .*git worktree remove.*' EXIT" "$review_inner_tmp/tmux.log" | head -n 1 || true)"
if [[ -z "$trap_check_line" ]]; then
    fail "kestic-agent-inner.sh review: could not extract trap line for execution check"
else
    mkdir -p "$review_inner_tmp/trap-bin" "$review_inner_tmp/trap-cwd"
    cat > "$review_inner_tmp/trap-bin/git" <<'TGIT'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$TRAP_GIT_LOG"
exit 0
TGIT
    cat > "$review_inner_tmp/trap-bin/rm" <<'TRM'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$TRAP_RM_LOG"
exit 0
TRM
    chmod +x "$review_inner_tmp/trap-bin/git" "$review_inner_tmp/trap-bin/rm"
    sentinel_warm="/var/tmp/kestic-warm-sentinel"
    sentinel_trav_dir="/var/tmp/kestic-trav-sentinel-dir"
    sentinel_trav_file="/var/tmp/kestic-trav-sentinel-file"
    tmp_wt_target="/tmp/kestic-wt-target-check"
    tmp_dossier="/tmp/review-dossier-check.sh"
    : > "$review_inner_tmp/trap-git.log"
    : > "$review_inner_tmp/trap-rm.log"
    (
        cd "$review_inner_tmp/trap-cwd"
        env "PATH=$review_inner_tmp/trap-bin:$PATH" \
            "TRAP_GIT_LOG=$review_inner_tmp/trap-git.log" \
            "TRAP_RM_LOG=$review_inner_tmp/trap-rm.log" \
            bash -euo pipefail -c "WT=/tmp/nonexistent-wt-$$; unset REPO_ROOT WT_TARGET DOSSIER_SCRIPT; $trap_check_line"
    ) || fail "review trap: failed with unset REPO_ROOT/WT_TARGET/DOSSIER_SCRIPT"
    (
        cd "$review_inner_tmp/trap-cwd"
        env "PATH=$review_inner_tmp/trap-bin:$PATH" \
            "TRAP_GIT_LOG=$review_inner_tmp/trap-git.log" \
            "TRAP_RM_LOG=$review_inner_tmp/trap-rm.log" \
            bash -euo pipefail -c "REPO_ROOT='$review_inner_tmp/trap-cwd'; WT=/tmp/nonexistent-wt-$$; WT_TARGET='$sentinel_warm'; DOSSIER_SCRIPT=''; $trap_check_line"
    ) || fail "review trap: failed with non-/tmp WT_TARGET"
    (
        cd "$review_inner_tmp/trap-cwd"
        env "PATH=$review_inner_tmp/trap-bin:$PATH" \
            "TRAP_GIT_LOG=$review_inner_tmp/trap-git.log" \
            "TRAP_RM_LOG=$review_inner_tmp/trap-rm.log" \
            bash -euo pipefail -c "REPO_ROOT='$review_inner_tmp/trap-cwd'; WT=/tmp/nonexistent-wt-$$; WT_TARGET='/tmp/..${sentinel_trav_dir}'; DOSSIER_SCRIPT='/tmp/..${sentinel_trav_file}'; $trap_check_line"
    ) || fail "review trap: failed on /tmp/.. traversal input"
    (
        cd "$review_inner_tmp/trap-cwd"
        env "PATH=$review_inner_tmp/trap-bin:$PATH" \
            "TRAP_GIT_LOG=$review_inner_tmp/trap-git.log" \
            "TRAP_RM_LOG=$review_inner_tmp/trap-rm.log" \
            bash -euo pipefail -c "REPO_ROOT='$review_inner_tmp/trap-cwd'; WT=/tmp/nonexistent-wt-$$; WT_TARGET='/tmp/'; DOSSIER_SCRIPT='/tmp/.'; $trap_check_line"
    ) || fail "review trap: failed on /tmp/ or /tmp/."
    (
        cd "$review_inner_tmp/trap-cwd"
        env "PATH=$review_inner_tmp/trap-bin:$PATH" \
            "TRAP_GIT_LOG=$review_inner_tmp/trap-git.log" \
            "TRAP_RM_LOG=$review_inner_tmp/trap-rm.log" \
            bash -euo pipefail -c "REPO_ROOT='$review_inner_tmp/trap-cwd'; WT=/tmp/nonexistent-wt-$$; WT_TARGET='$tmp_wt_target'; DOSSIER_SCRIPT='$tmp_dossier'; $trap_check_line"
    ) || fail "review trap: failed with /tmp WT_TARGET and DOSSIER_SCRIPT"
    if grep -qF "$sentinel_warm" "$review_inner_tmp/trap-rm.log"; then
        fail "review trap: attempted to delete non-/tmp sentinel target dir"
    fi
    if grep -qF "$sentinel_trav_dir" "$review_inner_tmp/trap-rm.log"; then
        fail "review trap: /tmp/.. traversal attempted to delete non-/tmp dir"
    fi
    if grep -qF "$sentinel_trav_file" "$review_inner_tmp/trap-rm.log"; then
        fail "review trap: /tmp/.. traversal attempted to delete non-/tmp file"
    fi
    if grep -qE '(^|[[:space:]])/tmp/?$' "$review_inner_tmp/trap-rm.log"; then
        fail "review trap: attempted to delete /tmp or /tmp/"
    fi
    grep -qF -- "-rf -- $tmp_wt_target" "$review_inner_tmp/trap-rm.log" \
        || fail "review trap: did not remove /tmp WT_TARGET"
    grep -qF -- "-f -- $tmp_dossier" "$review_inner_tmp/trap-rm.log" \
        || fail "review trap: did not remove /tmp DOSSIER_SCRIPT"
    grep -q 'worktree remove' "$review_inner_tmp/trap-git.log" \
        || fail "review trap: did not invoke git worktree remove"
    grep -q 'worktree prune' "$review_inner_tmp/trap-git.log" \
        || fail "review trap: did not invoke git worktree prune"

    # Real temporary git repo test: trap exits 0 and removes $WT, $WT_TARGET, and $DOSSIER_SCRIPT
    # even when the shell exits from inside $WT under bash -euo pipefail.
    real_repo="$review_inner_tmp/real-repo"
    mkdir -p "$real_repo"
    git -C "$real_repo" init -q -b main
    git -C "$real_repo" config user.name "Test"
    git -C "$real_repo" config user.email "test@example.com"
    echo "init" > "$real_repo/README.md"
    git -C "$real_repo" add README.md
    git -C "$real_repo" commit -q -m "initial"
    real_wt="$(mktemp -d -p /tmp)"
    real_wt_target="$(mktemp -d -p /tmp)"
    real_dossier="$(mktemp /tmp/review-dossier-test.XXXXXX.sh)"
    echo "marker" > "$real_wt_target/marker"
    echo "#!/usr/bin/env bash" > "$real_dossier"
    (
        cd "$real_repo"
        bash -euo pipefail -c "REPO_ROOT=\"\$PWD\"; WT='$real_wt'; WT_TARGET='$real_wt_target'; DOSSIER_SCRIPT='$real_dossier'; $trap_check_line; git worktree add --detach \"\$WT\" HEAD >/dev/null 2>&1; cd \"\$WT\""
    ) || fail "review trap (real git repo): failed when exiting from inside \$WT"
    if [[ -e "$real_wt" ]]; then
        fail "review trap (real git repo): \$WT was not removed"
    fi
    if [[ -e "$real_wt_target" ]]; then
        fail "review trap (real git repo): \$WT_TARGET was not removed"
    fi
    if [[ -e "$real_dossier" ]]; then
        fail "review trap (real git repo): \$DOSSIER_SCRIPT was not removed"
    fi
    wt_count="$(git -C "$real_repo" worktree list --porcelain | grep -c '^worktree ' || true)"
    [[ "$wt_count" == 1 ]] \
        || fail "review trap (real git repo): expected 1 remaining worktree, got $wt_count"
    rm -rf -- "$real_wt" "$real_wt_target" "$real_dossier" 2>/dev/null || true
fi

failures="$(wc -l < "$fail_log" | tr -d '[:space:]')"
if ((failures > 0)); then
    echo "test-kestic-agent-backends: $failures failure(s)" >&2
    exit 1
fi
echo "test-kestic-agent-backends: ok"

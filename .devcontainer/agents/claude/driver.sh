# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause
#
# Runtime driver for Claude Code, sourced by kestic-agent-inner.sh.

export CLAUDE_CONFIG_DIR="${CLAUDE_CONFIG_DIR:-$HOME/.claude}"
export DISABLE_AUTOUPDATER=1
export DISABLE_TELEMETRY=1
export DISABLE_ERROR_REPORTING=1

AGENT_DISPLAY_NAME="Claude Code"

agent_setup() {
    mkdir -p "$CLAUDE_CONFIG_DIR"
    # Bypass mode is the point of this sandbox; skip its one-time confirmation.
    local settings="$CLAUDE_CONFIG_DIR/settings.json" tmp
    if [[ ! -s "$settings" ]]; then
        echo '{}' > "$settings"
    fi
    tmp="$(mktemp "$CLAUDE_CONFIG_DIR/settings.json.XXXXXX")"
    jq '.skipDangerousModePermissionPrompt = true' "$settings" > "$tmp"
    mv "$tmp" "$settings"
}

agent_login() {
    exec claude --dangerously-skip-permissions --settings "$AGENT_DIR/settings.json"
}

# Populates AGENT_CMD for `start` or `resume`.
agent_launch_cmd() {
    local mode="$1" issue="$2" prompt="$3"
    # The settings come by flag, not as managed settings in /etc/claude-code:
    # an organisation's server-managed settings replace that file completely.
    local settings="$AGENT_DIR/settings.json"
    if [[ -n "${KESTIC_AGENT_COMPACT_WINDOW:-}" ]]; then
        [[ "$KESTIC_AGENT_COMPACT_WINDOW" =~ ^[1-9][0-9]{4,6}$ ]] \
            || { echo "KESTIC_AGENT_COMPACT_WINDOW must be a token count" >&2; return 1; }
        # The image's settings stay as they are; the override is a merged copy.
        settings="$CLAUDE_CONFIG_DIR/kestic-agent-settings.json"
        jq --argjson w "$KESTIC_AGENT_COMPACT_WINDOW" '.autoCompactWindow = $w' \
            "$AGENT_DIR/settings.json" > "$settings"
    fi
    AGENT_CMD=(claude --dangerously-skip-permissions --settings "$settings")
    if [[ "${KESTIC_AGENT_REMOTE_CONTROL:-1}" != 0 ]]; then
        AGENT_CMD+=(--remote-control "$HOSTNAME #$issue")
    fi
    if [[ -n "${KESTIC_AGENT_MODEL:-}" ]]; then
        AGENT_CMD+=(--model "$KESTIC_AGENT_MODEL")
    fi
    if [[ -n "${KESTIC_AGENT_EFFORT:-}" ]]; then
        AGENT_CMD+=(--effort "$KESTIC_AGENT_EFFORT")
    fi
    if [[ "$mode" == resume ]]; then
        AGENT_CMD+=(--continue)
    fi
    AGENT_CMD+=("$prompt")
}

# Extracts the reset epoch when Claude Code stopped at a usage limit
# («… hit your … limit · resets 4:10am (UTC)»), or prints 0.
agent_limit_reset() {
    local turn="$1" pane="$2" at reset now
    # The message may wrap onto the next line, so the lines are searched as one.
    at="$(printf '%s\n' "$pane" | grep -v '^[[:space:]]*$' | tail -n 15 |
        tr '\n' ' ' | grep 'hit your' | grep -o 'resets [0-9][0-9:]*[ap]m (UTC)' | tail -n 1 || true)"
    at="${at#resets }"
    at="${at% (UTC)}"
    if [[ -n "${KESTIC_AGENT_NOW+x}" && -n "$KESTIC_AGENT_NOW" ]]; then
        if [[ ! "$KESTIC_AGENT_NOW" =~ ^[0-9]+$ ]]; then
            echo 0
            return 0
        fi
        now=$((10#$KESTIC_AGENT_NOW))
    else
        now="$(date +%s)"
    fi
    if [[ -z "$at" || -z "$turn" || ! "$turn" =~ ^[0-9]+$ ]]; then
        echo 0
    elif reset="$(LC_ALL=C date -u -d "$(LC_ALL=C date -u -d "@$((10#$turn))" +%F) $at" +%s 2>/dev/null)"; then
        turn=$((10#$turn))
        ((reset >= turn)) || reset=$((reset + 86400))
        if ((reset - now > 5 * 3600 + 900)); then reset=0; fi
        echo "$reset"
    else
        echo 0
    fi
}

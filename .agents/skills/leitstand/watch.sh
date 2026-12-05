#!/usr/bin/env bash
#
# Leitstand watch loop: polls every 120 s and exits with the new events as soon as something
# needs the Leitstand. Seen events are kept in a per-instance state file, so a restarted loop
# does not report them again. Usage: watch.sh <instance> [seconds]
#
# Settings come from ${XDG_CONFIG_HOME:-~/.config}/leitstand/<instance>.env (see
# instance.env.example). Commands in it may contain {agent}, which is replaced by the agent name.
# Several instances can share one project via LEITSTAND_PROJECT, coordinate ownership through
# ${XDG_STATE_HOME:-~/.local/state}/leitstand/<project>/owners and exchange messages through
# ${XDG_STATE_HOME:-~/.local/state}/leitstand/<project>/inbox/<instance>/.
#
# Issue and pull request text is never read here. Whose comments count decides the jq file
# LEITSTAND_TRUST_JQ (functions trust_class and agent_pull, by numeric user ID); only the
# agent's own pull requests (opened by its App in this repository, never from a fork) are judged.
set -u

valid_name() {
    [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]
}

trim() {
    local s="$1"
    s="${s#"${s%%[![:space:]]*}"}"
    s="${s%"${s##*[![:space:]]}"}"
    printf '%s' "$s"
}

instance=${1:?usage: watch.sh <instance> [seconds]}
valid_name "$instance" || { echo "invalid instance name: $instance" >&2; exit 2; }
env_file="${XDG_CONFIG_HOME:-$HOME/.config}/leitstand/$instance.env"
[[ -r "$env_file" ]] || { echo "missing $env_file" >&2; exit 2; }
# shellcheck source=/dev/null
. "$env_file"

: "${LEITSTAND_REPO:?}" "${LEITSTAND_AGENTS:?}" "${LEITSTAND_MAINTAINER:?}" "${LEITSTAND_TRUST_JQ:?}"
: "${LEITSTAND_AGENT_STATE:=}" "${LEITSTAND_AGENT_PANE:=}"
: "${LEITSTAND_CHECKS:=verify CodeQL}" "${LEITSTAND_MAIN_PRS:=}"
: "${LEITSTAND_SUBAGENT_MAX_MIN:=25}" "${LEITSTAND_DISK_MIN_GB:=25}" "${LEITSTAND_IDLE_MAX_MIN:=30}"
# Console patterns; the defaults match Claude Code. An empty pattern disables its check.
: "${LEITSTAND_PROMPT_PATTERN=Do you want to proceed}"
: "${LEITSTAND_LIMIT_PATTERN=hit your .*limit}"
: "${LEITSTAND_LIMIT_RESET_PATTERN=resets [0-9:apm]* ([^)]*)}"
: "${LEITSTAND_SUBAGENT_PATTERN=◯ .* [0-9]+m [0-9]+s}"

project="${LEITSTAND_PROJECT:-$instance}"
valid_name "$project" || { echo "invalid LEITSTAND_PROJECT: $project" >&2; exit 2; }
if [[ -n "${LEITSTAND_DEFAULT_OWNER:-}" ]]; then
    case "$LEITSTAND_DEFAULT_OWNER" in
        0|1|true|false) ;;
        *) echo "invalid LEITSTAND_DEFAULT_OWNER: $LEITSTAND_DEFAULT_OWNER" >&2; exit 2 ;;
    esac
fi

cd "$LEITSTAND_REPO" || exit 1
[[ -r "$LEITSTAND_TRUST_JQ" ]] || { echo "cannot read LEITSTAND_TRUST_JQ=$LEITSTAND_TRUST_JQ" >&2; exit 2; }
TRUST=$(<"$LEITSTAND_TRUST_JQ")

umask 077
project_dir="${XDG_STATE_HOME:-$HOME/.local/state}/leitstand/$project"
if [[ "$instance" == "$project" ]]; then
    state_dir="$project_dir"
else
    state_dir="$project_dir/instances/$instance"
fi
owners_file="$project_dir/owners"
inbox_dir="$project_dir/inbox/$instance"
agent_issues_dir="$project_dir/agent-issues"
mkdir -p "$project_dir" "$state_dir"
chmod 700 "$project_dir" "$state_dir"

# One loop per instance: two loops on the same instance share its seen file, and the second
# would swallow events the first never reports. The lock is released when this process exits.
exec 9>>"$state_dir/lock"
if ! flock -n 9; then
    pid=""
    [[ -r "$state_dir/pid" ]] && pid=$(<"$state_dir/pid")
    echo "another watch loop runs for $instance (pid $pid); stop it or ask its session first" >&2
    exit 3
fi
echo $$ >"$state_dir/pid"
SEEN="$state_dir/seen"
touch "$SEEN"
budget="${2:-36000}"
[[ "$budget" =~ ^[0-9]+$ ]] || { echo "invalid seconds: $budget" >&2; exit 2; }
end=$(( $(date +%s) + budget ))

read -ra check_words <<<"$LEITSTAND_CHECKS"
if (( ${#check_words[@]} > 0 )); then
    checks_json=$(printf '%s\n' "${check_words[@]}" | jq -R . | jq -sc .)
else
    checks_json='[]'
fi

# Runs command template $1 for validated agent name $2.
for_agent() {
    [[ -n "$1" ]] || return 0
    valid_name "$2" || return 1
    bash -c "${1//\{agent\}/$2}" 2>/dev/null 9>&-
}

# A pull request as `red:<n>:<sha>` or `ready:<n>:<sha>`, judged by the required checks only.
pr_filter="$checks_json as \$checks | "'. as $p | ($p.statusCheckRollup | map(select(.name as $n | $checks | index($n)))) as $c
    | if ($c | any(.conclusion=="FAILURE")) then "red:\($p.number):\($p.headRefOid[0:7])"
      elif ($p.isDraft|not) and ($c|length) == ($checks|length) and ($c|all(.conclusion=="SUCCESS"))
      then "ready:\($p.number):\($p.headRefOid[0:7])"
      else empty end'

# Ownership state refreshed on every poll from <project_dir>/owners.
declare -A OWNER_TARGET=()
declare -A OWNER_STATUS=()
declare -A OWNER_FROM=()
declare -A OWNED_AGENTS_ALL=()
declare -A CONFIG_AGENTS=()
declare -A DYNAMIC_ISSUE_OWNER=()
multi_mode=0
is_default_owner=1

# Reads <project_dir>/owners:
#   agent:<name> | <instance> | active|handover | <time> [| <from>]
#   issue:<num>  | <instance> | active|handover | <time> [| <from>]
# German aliases aktiv|übergabe|uebergabe are accepted too.
# Without an owners file, non-empty LEITSTAND_DEFAULT_OWNER and a distinct LEITSTAND_PROJECT,
# the loop stays in single-instance mode and owns every event as before. When owners exists and
# LEITSTAND_DEFAULT_OWNER is unset/empty, the instance whose name equals the project stays the
# default owner unless LEITSTAND_DEFAULT_OWNER=0 is explicitly set.
load_owners() {
    OWNER_TARGET=()
    OWNER_STATUS=()
    OWNER_FROM=()
    OWNED_AGENTS_ALL=()
    DYNAMIC_ISSUE_OWNER=()
    multi_mode=0
    if [[ ( -f "$owners_file" && ! -L "$owners_file" ) || -n "${LEITSTAND_DEFAULT_OWNER:-}" || "$instance" != "$project" ]]; then
        multi_mode=1
    fi
    if (( multi_mode == 0 )); then
        is_default_owner=1
        return 0
    fi
    is_default_owner=0
    if [[ -n "${LEITSTAND_DEFAULT_OWNER:-}" ]]; then
        if [[ "$LEITSTAND_DEFAULT_OWNER" == 1 || "$LEITSTAND_DEFAULT_OWNER" == true ]]; then
            is_default_owner=1
        fi
    elif [[ "$instance" == "$project" ]]; then
        is_default_owner=1
    fi
    [[ -f "$owners_file" && ! -L "$owners_file" && -r "$owners_file" ]] || return 0

    local line key target status from extra norm_status agent_part
    while IFS= read -r line || [[ -n "$line" ]]; do
        line=$(trim "$line")
        [[ -z "$line" || "$line" == \#* ]] && continue
        extra=""
        IFS='|' read -r key target status _ from extra <<<"$line"
        key=$(trim "$key")
        target=$(trim "$target")
        status=$(trim "$status")
        from=$(trim "${from:-}")
        [[ "$key" =~ ^#([1-9][0-9]*)$ ]] && key="issue:${BASH_REMATCH[1]}"
        if [[ "$key" == agent:* ]]; then
            agent_part="${key#agent:}"
            valid_name "$agent_part" || continue
        elif [[ "$key" =~ ^issue:[1-9][0-9]*$ ]]; then
            :
        else
            continue
        fi
        valid_name "$target" || continue
        if [[ -n "$from" ]] && ! valid_name "$from"; then
            continue
        fi
        [[ -z "$(trim "${extra:-}")" ]] || continue
        case "$status" in
            active|aktiv) norm_status=active ;;
            handover|übergabe|uebergabe) norm_status=handover ;;
            *) continue ;;
        esac
        OWNER_TARGET["$key"]="$target"
        OWNER_STATUS["$key"]="$norm_status"
        OWNER_FROM["$key"]="$from"
        if [[ "$key" == agent:* ]]; then
            OWNED_AGENTS_ALL["$agent_part"]=1
        fi
    done <"$owners_file"
}

# Effective owner of agent $1 according to owners (empty if unrecorded or 4-col handover).
agent_effective_owner() {
    local key="agent:$1"
    if [[ -n "${OWNER_STATUS[$key]+x}" ]]; then
        if [[ "${OWNER_STATUS[$key]}" == active ]]; then
            printf '%s' "${OWNER_TARGET[$key]}"
        elif [[ -n "${OWNER_FROM[$key]}" ]]; then
            printf '%s' "${OWNER_FROM[$key]}"
        fi
    fi
}

# Records the current issue of an agent owned by this instance so other instances can read it
# without invoking LEITSTAND_AGENT_STATE (which may have side effects such as token renewal).
record_agent_issue() {
    local agent="$1" st_issue="$2" file tmp
    valid_name "$agent" || return 0
    mkdir -p "$agent_issues_dir" || return 1
    chmod 700 "$agent_issues_dir" || return 1
    file="$agent_issues_dir/$agent"
    if [[ "$st_issue" =~ ^[1-9][0-9]*$ ]]; then
        tmp=$(mktemp "$agent_issues_dir/.tmp.XXXXXX") || return 1
        printf '%s %s\n' "$st_issue" "$instance" >"$tmp" || { rm -f -- "$tmp"; return 1; }
        chmod 600 "$tmp" || { rm -f -- "$tmp"; return 1; }
        mv -- "$tmp" "$file" || { rm -f -- "$tmp"; return 1; }
    else
        rm -f -- "$file"
    fi
}

# Succeeds if this instance currently owns agent $1. During handover, ownership stays with the
# previous owner until the receiver confirms and sets status to active.
is_my_agent() {
    local agent="$1" key="agent:$1"
    (( multi_mode == 0 )) && return 0
    if [[ -n "${OWNER_STATUS[$key]+x}" ]]; then
        if [[ "${OWNER_STATUS[$key]}" == active ]]; then
            [[ "${OWNER_TARGET[$key]}" == "$instance" ]]
            return
        fi
        # Pending handover: receiver is not active yet; sender keeps ownership.
        if [[ -n "${OWNER_FROM[$key]}" ]]; then
            [[ "${OWNER_FROM[$key]}" == "$instance" ]]
            return
        fi
        [[ "${OWNER_TARGET[$key]}" == "$instance" ]] && return 1
        [[ -n "${CONFIG_AGENTS[$agent]+x}" ]]
        return
    fi
    [[ -n "${CONFIG_AGENTS[$agent]+x}" ]]
}

# Succeeds if this instance currently owns issue $1 (empty string = unowned / non-issue PR).
is_my_issue() {
    local n="$1" key="issue:$1" dyn target
    (( multi_mode == 0 )) && return 0
    if [[ -z "$n" ]]; then
        (( is_default_owner == 1 ))
        return
    fi
    if [[ -n "${OWNER_STATUS[$key]+x}" ]]; then
        if [[ "${OWNER_STATUS[$key]}" == active ]]; then
            [[ "${OWNER_TARGET[$key]}" == "$instance" ]]
            return
        fi
        # Pending handover: receiver is not active yet; sender keeps ownership.
        if [[ -n "${OWNER_FROM[$key]}" ]]; then
            [[ "${OWNER_FROM[$key]}" == "$instance" ]]
            return
        fi
        target="${OWNER_TARGET[$key]}"
        [[ "$target" == "$instance" ]] && return 1
        dyn="${DYNAMIC_ISSUE_OWNER[$n]:-}"
        if [[ -n "$dyn" && "$dyn" != "$target" ]]; then
            [[ "$dyn" == "$instance" ]]
            return
        fi
        (( is_default_owner == 1 ))
        return
    fi
    dyn="${DYNAMIC_ISSUE_OWNER[$n]:-}"
    if [[ -n "$dyn" ]]; then
        [[ "$dyn" == "$instance" ]]
        return
    fi
    (( is_default_owner == 1 ))
}

# Remembers since when agent $1 has been idle ($2 is its state) and reports `idle:<agent>:<since>`
# once it stays idle longer than LEITSTAND_IDLE_MAX_MIN. An idle agent with open work is stuck;
# an idle agent with nothing left to do is reported once per idle period.
idle_since() {
    valid_name "$1" || return 0
    local file="$state_dir/idle-$1" now since
    if [[ "$2" != idle ]]; then
        rm -f -- "$file"
        return 0
    fi
    now=$(date +%s)
    [[ -s "$file" ]] || echo "$now" >"$file"
    since=$(<"$file")
    (( now - since >= LEITSTAND_IDLE_MAX_MIN * 60 )) && echo "idle:$1:$(date -d "@$since" +%Y%m%d%H%M)"
    return 0
}

# Counts per issue or pull request, recomputed only when its updated_at changes:
# `<updated_at> <withheld> <class of the last trusted comment> <its time>`.
# withheld = items by anyone the trust file does not name (the body of an issue opened by
# someone else counts unless it carries the label adopted; the thread reader decides whether
# that adoption holds).
cached() {
    local file="$state_dir/count-$1" upd="$2"
    shift 2
    if [[ -s "$file" ]] && [[ "$(cut -d' ' -f1 "$file")" == "$upd" ]]; then
        cat "$file"
        return 0
    fi
    local lines
    lines=$("$@") || return 1
    printf '%s %s\n' "$upd" "$lines" | tee "$file"
}

# `<withheld> <last trusted class> <its time>` from lines `<time> <class>` on stdin, plus $1 more
# withheld. A withheld comment after the agent's question does not hide the question.
summarise() {
    sort | awk -v extra="$1" 'NF >= 2 { n += ($2 == "withheld") } NF >= 2 && $2 != "withheld" { last = $2; t = $1 }
        END { printf "%d %s %s\n", n + extra, (last == "" ? "none" : last), (t == "" ? "-" : t) }'
}

issue_counts() {
    local n="$1" body="$2" lines
    lines=$(gh api --paginate "repos/{owner}/{repo}/issues/$n/comments?per_page=100" \
        --jq "$TRUST .[] | \"\(.created_at) \(.user | trust_class)\"" 2>/dev/null) || return 1
    summarise "$body" <<<"$lines"
}

pr_counts() {
    local n="$1" lines more
    lines=$(gh api --paginate "repos/{owner}/{repo}/issues/$n/comments?per_page=100" \
        --jq "$TRUST .[] | \"\(.created_at) \(.user | trust_class)\"" 2>/dev/null) || return 1
    for kind in reviews comments; do
        more=$(gh api --paginate "repos/{owner}/{repo}/pulls/$n/$kind?per_page=100" \
            --jq "$TRUST .[] | \"\(.submitted_at // .created_at) \(.user | trust_class)\"" 2>/dev/null) || return 1
        lines+=$'\n'"$more"
    done
    summarise 0 <<<"$lines"
}

# question: and external: events of the open issues of milestone $2 (branch $1).
milestone_events() {
    local branch="$1" number n upd author held adopted body withheld last t
    number=$(gh api --paginate "repos/{owner}/{repo}/milestones?state=all&per_page=100" \
        --jq '.[] | "\(.number)\t\(.title)"' 2>/dev/null | awk -F'\t' -v t="$2" '$2 == t { print $1; exit }')
    if [[ ! "$number" =~ ^[0-9]+$ ]]; then
        echo "forge-error:$branch:$(date +%Y%m%d%H)"
        return 0
    fi
    gh api --paginate "repos/{owner}/{repo}/issues?milestone=$number&state=open&per_page=100" \
        --jq "$TRUST"' .[] | select(has("pull_request") | not)
            | "\(.number) \(.updated_at) \(.user | trust_class) \(any(.labels[]; .name == "needs-maintainer")) \(any(.labels[]; .name == "adopted"))"' \
        2>/dev/null | while read -r n upd author held adopted; do
        [[ "$n" =~ ^[0-9]+$ ]] || continue
        is_my_issue "$n" || continue
        body=0
        [[ "$author" == withheld && "$adopted" != true ]] && body=1
        if ! read -r _ withheld last t < <(cached "issue-$n" "$upd" issue_counts "$n" "$body"); then
            echo "forge-error:$branch:$(date +%Y%m%d%H)"
            continue
        fi
        # Only a question the agent asked last waits for the maintainer.
        [[ "$held" == true && "$last" == agent ]] && echo "question:$branch:#$n:$t"
        (( withheld > 0 )) && echo "external:$branch:#$n:$withheld"
    done
}

# pr: and external: events of the agent's own open pull requests into branch $1.
pr_events() {
    local branch="$1" own n upd head_ref issue_num withheld my_prs=""
    own=$(gh api --paginate "repos/{owner}/{repo}/pulls?base=$branch&state=open&per_page=100" \
        --jq "$TRUST .[] | select(agent_pull) | \"\(.number) \(.updated_at) \(.head.ref // \"-\")\"" 2>/dev/null) ||
        { echo "forge-error:$branch:$(date +%Y%m%d%H)"; return 0; }
    [[ -n "$own" ]] || return 0
    while read -r n upd head_ref; do
        [[ "$n" =~ ^[0-9]+$ ]] || continue
        issue_num=""
        if [[ "${head_ref:-}" =~ ^agent/issue-([1-9][0-9]*)$ ]]; then
            issue_num="${BASH_REMATCH[1]}"
        fi
        is_my_issue "$issue_num" || continue
        my_prs+="$n "
        if ! read -r _ withheld _ < <(cached "pr-$n" "$upd" pr_counts "$n"); then
            echo "forge-error:$branch:$(date +%Y%m%d%H)"
            continue
        fi
        (( withheld > 0 )) && echo "external:$branch:#$n:$withheld"
    done <<<"$own"
    [[ -n "$my_prs" ]] || return 0
    gh pr list --base "$branch" --state open --limit 200 --json number,isCrossRepository,isDraft,headRefOid,statusCheckRollup \
        --jq ".[] | select(.isCrossRepository == false) | $pr_filter" 2>/dev/null |
        awk -F: -v own="$my_prs" \
            'BEGIN { split(own, a, " "); for (i in a) mine[a[i]] = 1 } ($2 in mine)' | sed "s/^/pr:$branch:/"
}

# Unread messages in this instance's inbox: msg:<from>:<id>.
inbox_events() {
    [[ -d "$inbox_dir" && ! -L "$inbox_dir" ]] || return 0
    local f id from
    for f in "$inbox_dir"/*; do
        [[ -f "$f" && ! -L "$f" ]] || continue
        id=${f##*/}
        valid_name "$id" || continue
        from=$(awk '/^$/ { exit } /^From:[[:space:]]*/ { sub(/^From:[[:space:]]*/, ""); print; exit }' "$f" | tr -cd 'A-Za-z0-9._-')
        valid_name "$from" || from=unknown
        echo "msg:$from:$id"
    done
}

events() {
    local entry agent branch milestone st st_word st_issue pane line m other_owner recorded_issue n free level
    local -a entries=() main_prs=()
    local -A seen_agents=() seen_branches=()

    CONFIG_AGENTS=()
    IFS=';' read -ra entries <<<"$LEITSTAND_AGENTS"
    for entry in "${entries[@]}"; do
        [[ -n "$entry" ]] || continue
        IFS='|' read -r agent branch milestone <<<"$entry"
        [[ -n "$agent" ]] && valid_name "$agent" && CONFIG_AGENTS["$agent"]=1
    done

    load_owners

    # Build list of all known agents (configured here plus any listed in owners).
    for agent in "${!CONFIG_AGENTS[@]}"; do
        seen_agents["$agent"]=1
    done
    for agent in "${!OWNED_AGENTS_ALL[@]}"; do
        seen_agents["$agent"]=1
    done

    # First read foreign agents' published issue files (never invoke LEITSTAND_AGENT_STATE on
    # foreign agents), then poll owned agents so live owned state always takes precedence.
    if (( multi_mode == 1 )); then
        for agent in "${!seen_agents[@]}"; do
            is_my_agent "$agent" && continue
            recorded_issue=""
            if [[ -f "$agent_issues_dir/$agent" && ! -L "$agent_issues_dir/$agent" ]] \
                && read -r recorded_issue _ <"$agent_issues_dir/$agent" 2>/dev/null \
                && [[ "$recorded_issue" =~ ^[1-9][0-9]*$ ]]; then
                other_owner=$(agent_effective_owner "$agent")
                DYNAMIC_ISSUE_OWNER["$recorded_issue"]="${other_owner:-__other__}"
            fi
        done
    fi

    for agent in "${!seen_agents[@]}"; do
        is_my_agent "$agent" || continue
        if [[ -n "$LEITSTAND_AGENT_STATE" ]]; then
            st=$(for_agent "$LEITSTAND_AGENT_STATE" "$agent" | head -1)
            st_word=""
            st_issue=""
            read -r st_word st_issue _ <<<"$st"
            case "$st_word" in
                busy|idle) ;;
                *) echo "state:$agent:${st// /_}" ;;
            esac
            idle_since "$agent" "$st_word"
            if [[ "$st_issue" =~ ^[1-9][0-9]*$ ]]; then
                DYNAMIC_ISSUE_OWNER["$st_issue"]="$instance"
            fi
            if (( multi_mode == 1 )); then
                record_agent_issue "$agent" "$st_issue"
            fi
        fi
        pane=$(for_agent "$LEITSTAND_AGENT_PANE" "$agent" | grep -v '^[[:space:]]*$' | tail -n 25)
        [[ -n "$LEITSTAND_PROMPT_PATTERN" ]] && grep -q -- "$LEITSTAND_PROMPT_PATTERN" <<<"$pane" \
            && echo "prompt:$agent:$(date +%H)"
        [[ -n "$LEITSTAND_LIMIT_PATTERN" ]] && grep -q -- "$LEITSTAND_LIMIT_PATTERN" <<<"$pane" \
            && echo "limit:$agent:$(grep -o -- "${LEITSTAND_LIMIT_RESET_PATTERN:-.^}" <<<"$pane" | tail -1 | tr ' ' _)"
        if [[ -n "$LEITSTAND_SUBAGENT_PATTERN" ]]; then
            grep -E -- "$LEITSTAND_SUBAGENT_PATTERN" <<<"$pane" | while read -r line; do
                m=$(grep -oE '[0-9]+m [0-9]+s' <<<"$line" | head -1 | cut -dm -f1)
                (( m >= LEITSTAND_SUBAGENT_MAX_MIN )) \
                    && echo "subagent:$agent:over-${LEITSTAND_SUBAGENT_MAX_MIN}min:$(date +%Y%m%d%H)"
            done
        fi
    done

    for entry in "${entries[@]}"; do
        [[ -n "$entry" ]] || continue
        IFS='|' read -r _ branch milestone <<<"$entry"
        [[ -n "$branch" ]] || continue
        if [[ -z "${seen_branches["$branch|$milestone"]+x}" ]]; then
            seen_branches["$branch|$milestone"]=1
            milestone_events "$branch" "$milestone"
            pr_events "$branch"
        fi
    done

    inbox_events

    read -ra main_prs <<<"$LEITSTAND_MAIN_PRS"
    for n in "${main_prs[@]}"; do
        gh pr view "$n" --json number,state,isDraft,headRefOid,statusCheckRollup \
            --jq "select(.state==\"OPEN\") | $pr_filter" 2>/dev/null | sed "s/^/pr:main:/"
    done
    free=$(df -BG --output=avail / | tail -1 | tr -dc 0-9)
    for level in "$LEITSTAND_DISK_MIN_GB" 15 8; do
        (( free < level )) && echo "disk:below-${level}G"
    done
    true
}

# At least one pass, even when starting up took longer than the time budget.
while :; do
    # Children never inherit the lock, so a stopped loop does not leave it held by a straggler.
    new=$(events 9>&- | sort -u | grep -vxF -f "$SEEN" || true)
    if [[ -n "$new" ]]; then
        printf '%s\n' "$new" >>"$SEEN"
        echo "$(date +%H:%M) events:"
        printf '%s\n' "$new"
        exit 0
    fi
    (( $(date +%s) < end )) || break
    sleep 120 9>&-
done
echo "$(date +%H:%M) no events"

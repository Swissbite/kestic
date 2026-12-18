#!/usr/bin/env bash
#
# Leitstand watch loop: polls every 120 s and exits with the new events as soon as something
# needs the Leitstand. Seen events are kept in a per-instance state file, so a restarted loop
# does not report them again. Usage: watch.sh <instance> [seconds]
#
# Settings come from ${XDG_CONFIG_HOME:-~/.config}/leitstand/<instance>.env (see
# instance.env.example). Commands in it may contain {agent}, which is replaced by the agent name.
#
# Issue and pull request text is never read here. Whose comments count decides the jq file
# LEITSTAND_TRUST_JQ (functions trust_class and agent_pull, by numeric user ID); only the
# agent's own pull requests (opened by its App in this repository, never from a fork) are judged.
set -u

valid_name() {
    [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]
}

instance=${1:?usage: watch.sh <instance> [seconds]}
valid_name "$instance" || { echo "invalid instance name: $instance" >&2; exit 2; }
env_file="${XDG_CONFIG_HOME:-$HOME/.config}/leitstand/$instance.env"
[[ -r "$env_file" ]] || { echo "missing $env_file" >&2; exit 2; }
# shellcheck source=/dev/null
. "$env_file"

: "${LEITSTAND_REPO:?}" "${LEITSTAND_AGENTS:?}" "${LEITSTAND_TRUST_JQ:?}"
: "${LEITSTAND_AGENT_STATE:=}" "${LEITSTAND_AGENT_PANE:=}"
: "${LEITSTAND_CHECKS:=verify CodeQL}" "${LEITSTAND_MAIN_PRS:=}"
: "${LEITSTAND_SUBAGENT_MAX_MIN:=25}" "${LEITSTAND_DISK_MIN_GB:=25}" "${LEITSTAND_IDLE_MAX_MIN:=30}"
# Console patterns; the defaults match Claude Code. An empty pattern disables its check.
: "${LEITSTAND_PROMPT_PATTERN=Do you want to proceed}"
: "${LEITSTAND_LIMIT_PATTERN=hit your .*limit}"
: "${LEITSTAND_LIMIT_RESET_PATTERN=resets [0-9:apm]* ([^)]*)}"
: "${LEITSTAND_SUBAGENT_PATTERN=◯ .* [0-9]+m [0-9]+s}"

cd "$LEITSTAND_REPO" || exit 1
[[ -r "$LEITSTAND_TRUST_JQ" ]] || { echo "cannot read LEITSTAND_TRUST_JQ=$LEITSTAND_TRUST_JQ" >&2; exit 2; }
TRUST=$(<"$LEITSTAND_TRUST_JQ")

umask 077
state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/leitstand/$instance"
mkdir -p "$state_dir"
chmod 700 "$state_dir"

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

# A pull request as `red:<n>:<full-sha>` or `ready:<n>:<full-sha>`, judged by the required checks only.
pr_filter="$checks_json as \$checks | "'. as $p | ($p.statusCheckRollup | map(select(.name as $n | $checks | index($n)))) as $c
    | if ($c | any(.conclusion=="FAILURE")) then "red:\($p.number):\($p.headRefOid)"
      elif ($p.isDraft|not) and ($c|length) == ($checks|length) and ($c|all(.conclusion=="SUCCESS"))
      then "ready:\($p.number):\($p.headRefOid)"
      else empty end'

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
    local branch="$1" hour="$3" milestones number issues n upd author held adopted body withheld last t
    milestones=$(gh api --paginate "repos/{owner}/{repo}/milestones?state=all&per_page=100" \
        --jq '.[] | "\(.number)\t\(.title)"' 2>/dev/null) ||
        { echo "forge-error:$branch:$hour"; return 0; }
    number=$(awk -F'\t' -v t="$2" '$2 == t { print $1; exit }' <<<"$milestones")
    if [[ ! "$number" =~ ^[0-9]+$ ]]; then
        echo "forge-error:$branch:$hour"
        return 0
    fi
    issues=$(gh api --paginate "repos/{owner}/{repo}/issues?milestone=$number&state=open&per_page=100" \
        --jq "$TRUST"' .[] | select(has("pull_request") | not)
            | "\(.number) \(.updated_at) \(.user | trust_class) \(any(.labels[]; .name == "needs-maintainer")) \(any(.labels[]; .name == "adopted"))"' \
        2>/dev/null) ||
        { echo "forge-error:$branch:$hour"; return 0; }
    [[ -n "$issues" ]] || return 0
    while read -r n upd author held adopted; do
        [[ "$n" =~ ^[0-9]+$ ]] || continue
        body=0
        [[ "$author" == withheld && "$adopted" != true ]] && body=1
        if ! read -r _ withheld last t < <(cached "issue-$n" "$upd" issue_counts "$n" "$body"); then
            echo "forge-error:$branch:$hour"
            continue
        fi
        # Only a question the agent asked last waits for the maintainer.
        [[ "$held" == true && "$last" == agent ]] && echo "question:$branch:#$n:$t"
        (( withheld > 0 )) && echo "external:$branch:#$n:$withheld"
    done <<<"$issues"
}

# pr: and external: events of the agent's own open pull requests into branch $1.
pr_events() {
    local branch="$1" hour="$2" own n upd withheld my_prs="" pr_list
    own=$(gh api --paginate "repos/{owner}/{repo}/pulls?base=$branch&state=open&per_page=100" \
        --jq "$TRUST .[] | select(agent_pull) | \"\(.number) \(.updated_at)\"" 2>/dev/null) ||
        { echo "forge-error:$branch:$hour"; return 0; }
    [[ -n "$own" ]] || return 0
    while read -r n upd; do
        [[ "$n" =~ ^[0-9]+$ ]] || continue
        my_prs+="$n "
        if ! read -r _ withheld _ < <(cached "pr-$n" "$upd" pr_counts "$n"); then
            echo "forge-error:$branch:$hour"
            continue
        fi
        (( withheld > 0 )) && echo "external:$branch:#$n:$withheld"
    done <<<"$own"
    [[ -n "$my_prs" ]] || return 0
    pr_list=$(gh pr list --base "$branch" --state open --limit 200 --json number,isCrossRepository,isDraft,headRefOid,statusCheckRollup \
        --jq ".[] | select(.isCrossRepository == false) | $pr_filter" 2>/dev/null) ||
        { echo "forge-error:$branch:$hour"; return 0; }
    [[ -n "$pr_list" ]] || return 0
    awk -F: -v own="$my_prs" \
        'BEGIN { split(own, a, " "); for (i in a) mine[a[i]] = 1 } ($2 in mine)' <<<"$pr_list" | sed "s/^/pr:$branch:/"
}

events() {
    local entry agent branch milestone st st_word pane line m n main_pr free level hour
    local -a entries=() main_prs=()
    local -A seen_agents=() seen_branches=()

    hour=$(date +%Y%m%d%H)
    IFS=';' read -ra entries <<<"$LEITSTAND_AGENTS"

    for entry in "${entries[@]}"; do
        [[ -n "$entry" ]] || continue
        IFS='|' read -r agent branch milestone <<<"$entry"
        if [[ -n "$agent" ]] && valid_name "$agent" && [[ -z "${seen_agents["$agent"]+x}" ]]; then
            seen_agents["$agent"]=1
            if [[ -n "$LEITSTAND_AGENT_STATE" ]]; then
                st=$(for_agent "$LEITSTAND_AGENT_STATE" "$agent" | head -1)
                st_word=""
                read -r st_word _ <<<"$st"
                case "$st_word" in
                    busy|idle) ;;
                    *) echo "state:$agent:${st// /_}" ;;
                esac
                idle_since "$agent" "$st_word"
            fi
            pane=$(for_agent "$LEITSTAND_AGENT_PANE" "$agent" | grep -v '^[[:space:]]*$' | tail -n 25)
            [[ -n "$LEITSTAND_PROMPT_PATTERN" ]] && grep -q -- "$LEITSTAND_PROMPT_PATTERN" <<<"$pane" \
                && echo "prompt:$agent:$hour"
            [[ -n "$LEITSTAND_LIMIT_PATTERN" ]] && grep -q -- "$LEITSTAND_LIMIT_PATTERN" <<<"$pane" \
                && echo "limit:$agent:$(grep -o -- "${LEITSTAND_LIMIT_RESET_PATTERN:-.^}" <<<"$pane" | tail -1 | tr ' ' _)"
            if [[ -n "$LEITSTAND_SUBAGENT_PATTERN" ]]; then
                grep -E -- "$LEITSTAND_SUBAGENT_PATTERN" <<<"$pane" | while read -r line; do
                    m=$(grep -oE '[0-9]+m [0-9]+s' <<<"$line" | head -1 | cut -dm -f1)
                    [[ "$m" =~ ^[0-9]+$ ]] && (( 10#$m >= LEITSTAND_SUBAGENT_MAX_MIN )) \
                        && echo "subagent:$agent:over-${LEITSTAND_SUBAGENT_MAX_MIN}min:$hour"
                done
            fi
        fi
        [[ -n "$branch" ]] || continue
        if [[ -z "${seen_branches["$branch|$milestone"]+x}" ]]; then
            seen_branches["$branch|$milestone"]=1
            milestone_events "$branch" "$milestone" "$hour"
            pr_events "$branch" "$hour"
        fi
    done

    read -ra main_prs <<<"$LEITSTAND_MAIN_PRS"
    for n in "${main_prs[@]}"; do
        main_pr=$(gh pr view "$n" --json number,state,isDraft,headRefOid,statusCheckRollup \
            --jq "select(.state==\"OPEN\") | $pr_filter" 2>/dev/null) ||
            { echo "forge-error:main:$hour"; continue; }
        [[ -n "$main_pr" ]] && sed "s/^/pr:main:/" <<<"$main_pr"
    done
    free=$(df -BG --output=avail / | tail -1 | tr -dc 0-9)
    if [[ "$free" =~ ^[0-9]+$ ]]; then
        for level in "$LEITSTAND_DISK_MIN_GB" 15 8; do
            (( 10#$free < level )) && echo "disk:below-${level}G:$hour"
        done
    fi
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

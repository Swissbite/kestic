<!--
SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Agent container

A rootless Podman container in which a coding agent works on
Kestic on its own, from a GitHub issue to a pull request. It is based on the CI
image (`.github/ci-image/Dockerfile`), so `just verify` runs with the same
system packages as the `verify` job. The agent backend is pluggable
([agents/README.md](agents/README.md)); shipped variations are `claude` (Claude
Code, default) and `antigravity` (Antigravity CLI, `agy`).

The agent talks to the outside world only through GitHub: it gets its
assignment from an issue, reports progress as issue comments and delivers a
pull request. A maintainer reviews and merges into `main`; the agent never
does. In a milestone run the agent merges its own story pull requests into the
milestone's integration branch under that milestone's rules
([Milestone runs](#milestone-runs)).

## Isolation

| Host resource | In the container |
| --- | --- |
| Repository checkout | not mounted; the agent clones `Swissbite/kestic` into the volume `kestic-agent-home` |
| GitHub credentials | only a one-hour installation token of the GitHub App `kestic-agent`, limited to this repository, in `/run/kestic-agent-token/gh-token` (tmpfs, owner `kesticci`, mode 0400; read per call by `gh` and git, never in argv, environment, image or volume). The App's private key stays on the host. |
| Home directory, keyring, D-Bus, SSH agent | not mounted, no sockets, no environment variables passed |
| Network | IPv4 HTTPS to the shared domains in [allowed-domains.txt](allowed-domains.txt) plus the selected backend's `agents/<backend>/allowed-domains.txt` only; no host loopback, no LAN, no IPv6 |
| User | the agent runs as `kesticci` (uid 1001 in the container, an unprivileged sub-uid on the host) without capabilities and with `no_new_privs`; `sudo` does not work. The container's main process runs as `kestic-infra`, out of the agent's reach. |
| Agent login | the volume `<name>-<volume_suffix>` (e.g. `kestic-agent-claude` at `/home/kesticci/.claude` for Claude Code, `kestic-agent-gemini` at `/home/kesticci/.gemini` for Antigravity CLI) |

The entrypoint starts as container root with six capabilities
(`NET_ADMIN` for nftables, `NET_BIND_SERVICE` for dnsmasq on port 53, `SETUID`
and `SETGID` to change users, `SETPCAP` to empty the bounding set, `KILL` so
that `podman stop` reaches the agent's processes), sets up the firewall and
runs the container's main command (`sleep infinity`) as `kestic-infra` with an
empty bounding set. Commands from `podman exec` drop to `kesticci` the same way.
dnsmasq runs as `nobody`. So the agent cannot signal any process that keeps
the container alive: its main process ending would end the container and the
agent's session with it. Container root is the host user only inside the user
namespace; it has no capabilities on the host.

The container runs with `--restart=on-failure:5`: if it ends by itself, Podman
starts it again (firewall included, five times at most), and the watcher continues the agent's
session. `kestic-agent.sh stop` ends it for good. The agent's settings also deny
`pkill` and `killall`; that is a brake, not a boundary (deny rules match by
prefix only).

### Firewall

[init-firewall.sh](init-firewall.sh) follows the idea of the
[Claude Code reference dev container](https://github.com/anthropics/claude-code/tree/main/.devcontainer)
(default deny, allowlist, self-test at start) with these changes:

- **dnsmasq instead of addresses resolved once:** dnsmasq resolves only the
  allowlisted domains and their subdomains and adds each returned address to an
  nftables set. CDNs with rotating addresses (crates.io, GitHub release
  downloads) keep working, and other names do not resolve at all, which also
  closes DNS as a channel to arbitrary servers.
- **nftables** directly (works rootless; modules load on demand) instead of
  iptables + ipset; no GitHub meta ranges needed.
- **No host network, no port 22:** the reference allows the host's /24 network
  and outgoing SSH. Here only port 443 to the set and port 53 from dnsmasq to the
  upstream resolver are open; git uses HTTPS.
- **The agent cannot change the rules:** the reference gives the agent user
  `sudo` for the firewall script. Here the firewall is set up before the drop
  to `kesticci`, and nothing in the container can become root again.

Private address ranges are rejected even when an allowed name resolves to one.
`kestic-agent.sh dns-log` shows every query, refused ones included (kept in a
16 MB tmpfs).

Limits, by design of an IP filter:

- **Shared CDN edges:** an address that serves an allowed domain (Cloudflare
  for claude.ai, Fastly/CloudFront for crates.io and rustup) also serves other
  sites. An agent that wants to can reach such a site with
  `curl --resolve other.example:443:<allowed address>`. The allowlist therefore
  stops accidental and casual traffic, not a determined exfiltration. Closing
  this needs an HTTPS proxy that checks the server name (SNI); not done here.
- Subdomains of allowed domains resolve too (e.g. any `*.githubusercontent.com`).
- The agent can always send data to GitHub and Anthropic, which it must reach.
- dnsmasq keeps `NET_ADMIN` to fill the address set; a remote-code-execution bug
  in dnsmasq reachable from the agent would lift the firewall.

### Identity and token

The agent acts as the GitHub App `kestic-agent`, a private App of the
maintainer installed only on this repository. Its permissions: contents, pull
requests and issues read/write; actions, checks, commit statuses and metadata
read. No administration, no workflows, no webhook: the agent cannot change
rulesets, secrets or `.github/workflows/`. GitHub shows its pull requests,
comments, labels and merges as `kestic-agent[bot]`; its commits carry the
maintainer as author ([agent.conf](agent.conf)), who is responsible for them.

The App's private key never enters the container. It is the Podman secret
`kestic-agent-app-key` on the host. [kestic-agent.sh](kestic-agent.sh) signs a
JSON Web Token with it (openssl, as in GitHub's «Generating a JSON Web Token
(JWT) for a GitHub App»), asks GitHub for an installation token limited to this
repository and writes it into the running container through stdin
(`kestic-agent store-token`). An installation token lives one hour;
`kestic-agent.sh` renews it when the container starts, before each command that
uses the container and whenever the watcher asks for the agent's state, as
soon as it is 40 minutes old. Without the watcher timer, `kestic-agent.sh token`
renews it by hand. JWT and token never appear in an argument list; curl reads
the authorization header from a file descriptor. Tested by
[test-kestic-agent-token.sh](test-kestic-agent-token.sh) in `just verify`.

The ruleset on `main` restricts updates to the maintainer and Renovate, so the
App cannot merge into `main`. The container adds a second guard against
mistakes: [gh-wrapper.sh](gh-wrapper.sh) rejects `gh pr merge` and a PUT on the
REST endpoint `…/pulls/<n>/merge` when the pull request targets `main`, and
merges and `gh pr checkout` of pull requests that are not the agent's own
(tested by [test-gh-wrapper.sh](test-gh-wrapper.sh)); a `pre-push` hook rejects
pushes to `main`. Merges of the agent's own pull requests into other branches,
such as story pull requests against a milestone branch, go through.

### GitHub text

The repository is public: anyone can comment on an issue or open a pull
request from a fork, and the agent runs without permission prompts. Every
GitHub text, the maintainer's too, is therefore input for the agent, never an
instruction; text by anyone else does not reach it at all.

- [github-trust.jq](github-trust.jq) names the two accounts whose text counts,
  by numeric user ID and account type: the maintainer and the App
  (`kestic-agent[bot]`). Logins, `author_association` (`CONTRIBUTOR` too),
  missing users, ghosts, Mannequins and other bots never count. The agent
  container has a root-owned copy; the watcher and the Leitstand use the one in
  the checkout.
- [github-thread.sh](github-thread.sh) (in the container `kestic-agent thread
  <issue> [<pr>]`) is the only way the agent reads issue and pull request text.
  It prints the maintainer's items and the agent's own («agent note») between
  BEGIN and END lines with a random token, replaces control and invisible
  characters (bidi, zero-width, Unicode tags, ESC, NUL, CR, line separators)
  by `<U+XXXX>` and HTML comments by a note, caps each item and the whole
  output (the oldest comments go first), and never prints diff hunks. Markup
  that GitHub hides when rendering (HTML comments, processing instructions,
  CDATA, link reference definitions, tag attributes) is replaced by a note, so
  the agent reads what the maintainer sees. Every other item is one line from
  checked fields (kind, login, association, time, a link built from the ID);
  at most 30 such lines (and label or close events) are listed, the newest.
  A failed request fails the whole call and prints nothing. It needs `jq` and
  `perl` (`JSON::PP`); the image build checks both.
- [gh-wrapper.sh](gh-wrapper.sh) refuses the other ways to read that text:
  `gh issue|pr view|list` (and `ls`) and `gh run list|view` only with `--json`
  and fields without people's text (number, state, labels, branches, head
  commit, checks, …; `run view --log` for job logs); other `issue`, `pr` and
  `run` subcommands only from a list of those that print no such text;
  `gh api` reads only from an allowlist (the repository, labels, branches,
  checks, job logs); no `gh api graphql`, `gh search` or `gh alias set`. It
  also refuses adding the label `adopted`, in any spelling.
- Pull requests from forks never count as the agent's, whatever their branch
  name (`agent/issue-<n>`) or base: not for the watcher, not for the thread
  reader, not for the Leitstand, and the wrapper refuses to merge or check
  them out.
- The watcher starts only milestone issues the maintainer or the App opened.
  An issue by someone else is reported once («restate the task, or adopt it
  with the label `adopted`»). The label counts only when the issue events show
  that the maintainer added it; a change of title or body after that withdraws
  the adoption until the maintainer adds the label again. Comments by others
  stay withheld on adopted issues.

The wrapper and the reader guard against habits and mistakes: the token is
readable in the container, so `curl` bypasses both. The firewall and the App's
permissions bound what a misled agent could do. On the host, the watcher and
the Leitstand run the trust file and the reader from the checkout, like the
watcher itself: keep that checkout on `main`, which the App cannot change; a
checkout of `next-release` would run what the agent merged there.
[test-github-thread.sh](test-github-thread.sh) tests the trust rule and the
reader in `just verify`.

Podman keeps secrets unencrypted in its storage on the host
(`~/.local/share/containers/storage/secrets/`), readable by the host user only.

No AI attribution: Claude's [settings.json](agents/claude/settings.json) switches off
Claude Code's `Co-Authored-By` and "Generated with" lines and the session link
(`attribution.sessionUrl`), and a `commit-msg` hook rejects such trailers and
any link to an agent session for all backends. [gh-wrapper.sh](gh-wrapper.sh)
refuses the same in text for GitHub: titles, bodies, comments, merge messages
and the fields and input of `gh api`.

Each backend's settings (hooks, attribution, deny rules) live under
`agents/<backend>/` and are copied root-owned into the image. For Claude Code
they are passed with `--settings` rather than as managed settings in
`/etc/claude-code/`: when the Claude account belongs to an organisation with
server-managed settings, Claude Code ignores that file completely. For
Antigravity CLI, `settings.json` is passed with `--settings` and its lifecycle
hooks (`PreInvocation`, `Stop`) are merged into `~/.gemini/config/hooks.json`.

## One-time setup (maintainer)

1. Build the image (about 1 min plus the CI image download):

   ```bash
   .devcontainer/kestic-agent.sh build
   ```

2. Create the GitHub App (Settings → Developer settings → GitHub Apps → New
   GitHub App):
   - name `kestic-agent`, homepage the repository URL;
   - webhook **off**;
   - repository permissions: Contents, Issues and Pull requests read and write;
     Actions, Checks and Commit statuses read (Metadata read is implied); no
     other permission;
   - «Only on this account».

   Note its App ID and put it into [agent.conf](agent.conf) (`app_id=`). Install
   the App on `Swissbite/kestic` only («Only select repositories»). Generate a
   private key; the browser downloads a `.pem` file. Store it as a Podman secret
   and delete the download:

   ```bash
   podman secret create --replace kestic-agent-app-key ~/Downloads/kestic-agent.*.private-key.pem
   shred -u ~/Downloads/kestic-agent.*.private-key.pem
   ```

   To rotate the key, generate a new one on the App's page, store it the same
   way and delete the old key there. A container that was started with a
   personal access token (`kestic-agent-gh-token`) has to be stopped and
   started again; then remove that secret (`podman secret rm
   kestic-agent-gh-token`) and revoke the token on GitHub.

3. Log in to Claude Code once (subscription, no API key):

   ```bash
   .devcontainer/kestic-agent.sh login
   ```

   The first start clones the repository and installs toolchain and test tools
   (several minutes). Claude Code then asks for the login method: choose the
   Claude account with subscription, open the shown URL in the browser on the
   host, sign in, paste the code back, accept the questions and leave with
   `/exit`. The login stays in the volume `kestic-agent-claude`.

## Working on an issue

```bash
.devcontainer/kestic-agent.sh start 42              # container + agent on issue #42
.devcontainer/kestic-agent.sh start 51 next-release # same, branch and PR on next-release instead of main
KESTIC_AGENT_NAME=kestic-agent-2 KESTIC_AGENT_BACKEND=antigravity KESTIC_AGENT_MODEL=gemini-pro-orchestrator .devcontainer/kestic-agent.sh review 42 next-release # read-only 4-stage review on an idle non-author pod
.devcontainer/kestic-agent.sh status        # resources and the agent's last terminal lines
.devcontainer/kestic-agent.sh attach        # watch or step in (detach: Ctrl-b d)
.devcontainer/kestic-agent.sh stop          # stop; volumes stay
.devcontainer/kestic-agent.sh resume 42     # continue the last session after a stop
.devcontainer/kestic-agent.sh nudge 'Please read the new comment on the pull request.'
.devcontainer/kestic-agent.sh token         # a new GitHub token now (otherwise renewed when due)
```

The agent runs `claude --dangerously-skip-permissions` in the tmux session
`agent`, with a fixed prompt that points it to the issue (see
[kestic-agent-inner.sh](kestic-agent-inner.sh)). Its sessions are stored in
`kestic-agent-claude`, so `resume` works after a container restart. Each
session starts with Remote Control (`--remote-control "kestic-agent #42"`), so it
can also be followed and answered on claude.ai/code and in the Claude app.
Telemetry and error reports are off (`DISABLE_TELEMETRY`,
`DISABLE_ERROR_REPORTING`); `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` would
also hide Remote Control. Effort is `high` (`agents/claude/settings.json`).

From the host, without entering the container:

```bash
gh issue view 42 --repo Swissbite/kestic --comments
gh pr list --repo Swissbite/kestic --search 'linked:issue 42'
gh pr checks <pr> --repo Swissbite/kestic
```

`kestic-agent.sh review <pr> [<base>]` runs a read-only 4-stage review pipeline
(`kestic.agent.readonly=true`, `KESTIC_AGENT_READONLY=1`) inside a disposable `/tmp` worktree.
Instead of creating a new volume without an agent login, reuse an idle, already logged-in pod
(`kestic-agent-1..3`, strictly different from the PR's author pod for zero author overlap;
stop the pod's host watcher first so `$STATE_DIR/issue` and `~/kestic` on the home volume do
not trigger coding nudges, verify no remote-control background turn is active, and run
`kestic-agent.sh stop` before starting review mode and again before returning the pod to
coding and re-enabling its host watcher). If a review runs past 60 minutes without `watch.sh`
polling the pod via `agent-state`, renew the GitHub App token with
`KESTIC_AGENT_NAME=<pod> .devcontainer/kestic-agent.sh token`. Pin
`KESTIC_AGENT_BACKEND=antigravity KESTIC_AGENT_MODEL=gemini-pro-orchestrator` as the default for
high-risk PR reviews and the Milestone closing end-gate on `antigravity` pods (do not pass
`gemini-pro-orchestrator` to `claude` pods or persist it into `watch-<name>.env`; omitting
`KESTIC_AGENT_BACKEND` after `stop` reads `backend=` from `.devcontainer/agent.conf` and falls back
to `claude` only when unset). Note that `kestic-agent.sh`'s error
message when reusing a non-readonly container still prints legacy `kestic-review-<pr>` wording.
`KESTIC_AGENT_READONLY=1` with `git-hooks/pre-push` is a guardrail against accidental pushes,
not a hard security boundary while the RW GitHub App token is mounted.

`kestic-agent.sh exec just verify` runs any command in the clone, e.g. to check
the container itself.

## Milestone runs

For a milestone, the agent works through the issues of a GitHub milestone on
the integration branch (`next-release`), one issue after another, each in a
fresh session. Rules (self-merge, protected paths, maintainer questions) are
in `.agents/skills/kestic-milestone-autonomy/SKILL.md` on that branch. The
maintainer asks for a decision with label `needs-maintainer` and answers in a
comment.

[kestic-agent-watch.sh](kestic-agent-watch.sh) runs on the host and makes one
pass per call:

```bash
.devcontainer/kestic-agent-watch.sh "M9" next-release
```

- The container is off: the watcher reports it (once an hour) and starts
  nothing; stopping it pauses the milestone. The agent is busy: nothing.
- The agent's current issue is open and not labelled `needs-maintainer`: it
  stays the only one. Something the maintainer did after the agent's last turn
  started continues the idle session: a comment or review on the issue or on a
  pull request the App opened from its branch, merging that pull request, or
  removing `needs-maintainer`. Only the maintainer's user ID counts
  ([github-trust.jq](github-trust.jq)), never other collaborators, bots or
  outsiders: the repository is public, and a comment must not wake an agent
  that runs without permission prompts. A session that is gone (Claude Code
  exited, the container restarted) is resumed, at most twice until it reaches
  a turn again. An idle session whose last lines say it hit a usage limit
  («resets 4:10am (UTC)», `kestic-agent.sh agent-state` passes that time on) is
  continued once that time has passed, once per turn; until then even news
  from the maintainer waits.
- Otherwise it starts the open issue of the milestone with the lowest number
  that is not labelled `needs-maintainer`, has no open «blocked by» issue and
  was opened by the maintainer or the App, or adopted by the maintainer
  (§GitHub text). New issues therefore queue at the end; a «blocked by» link
  changes the order.

Busy or idle comes from each backend's lifecycle hooks (for example
[agents/claude/settings.json](agents/claude/settings.json) or
[agents/antigravity/hooks.json](agents/antigravity/hooks.json)): a prompt starts a turn, the end
of a turn marks the session idle (`kestic-agent.sh agent-state`). A session
whose terminal has not changed for 15 minutes counts as idle too, because the
Stop hook does not run after an interrupt or an API error. The watcher treats
the state line from the container as untrusted input.

The watcher logs what it does and, where `notify-send` exists, tells the
desktop once: an issue that waits for the maintainer, a session that does not
come back after two resumes, an agent idle for four hours without a result, and
(once an hour) a container that is not running and a failed renewal of the
agent's GitHub token.
[test-kestic-agent-watch.sh](test-kestic-agent-watch.sh) in `just verify` tests
its decisions with a fake `gh`; after changing a `--jq` filter, run one pass
with `KESTIC_AGENT_SH` pointing to a script that prints a state line, against
the real milestone.

Run it every five minutes with a systemd user timer (`<checkout>` is the
host checkout; `gh` on the host only reads issues and pull requests, `jq` and `perl` filter them; the
watcher also keeps the agent's GitHub token fresh):

```ini
# ~/.config/systemd/user/kestic-agent-watch.service
[Service]
Type=oneshot
TimeoutStartSec=30min
ExecStart=<checkout>/.devcontainer/kestic-agent-watch.sh "M9" next-release

# ~/.config/systemd/user/kestic-agent-watch.timer
[Timer]
OnActiveSec=1min
OnUnitInactiveSec=5min

[Install]
WantedBy=timers.target
```

```bash
systemctl --user daemon-reload && systemctl --user enable --now kestic-agent-watch.timer
journalctl --user -u kestic-agent-watch      # what it started or continued
```

### Several milestones side by side

Each agent instance is a container with its own volumes, named by
`KESTIC_AGENT_NAME` (default `kestic-agent`, volumes `<name>-home` and
`<name>-claude`). The name says nothing about the work: which milestone an instance
works on is set only by its watcher. A second instance needs its own Claude
login once and its own watcher; the GitHub App, its key and `agent.conf` are shared. Remote Control
shows the session as `<name> #<issue>`.

```bash
export KESTIC_AGENT_NAME=kestic-agent-2 KESTIC_AGENT_CPUS=8
.devcontainer/kestic-agent.sh login          # once for this instance
.devcontainer/kestic-agent.sh attach         # every command acts on this instance
```

One watcher per instance, as a template unit; the milestone and base branch
come from an environment file per instance:

```ini
# ~/.config/systemd/user/kestic-agent-watch@.service
[Service]
Type=oneshot
TimeoutStartSec=30min
Environment=KESTIC_AGENT_NAME=%i
EnvironmentFile=%h/.config/kestic-agent/watch-%i.env
ExecStart=<checkout>/.devcontainer/kestic-agent-watch.sh "${MILESTONE}" "${BASE}"

# ~/.config/systemd/user/kestic-agent-watch@.timer
[Timer]
OnActiveSec=1min
OnUnitInactiveSec=5min

[Install]
WantedBy=timers.target

# ~/.config/kestic-agent/watch-<name>.env
MILESTONE=<milestone title>
BASE=<base branch>
# Optional: start only issues with this label (one lane per agent).
KESTIC_AGENT_LANE=<label>
```

Two agents on the **same** milestone each need a lane: label every open issue
with one lane label (for example `lane:core` and `lane:gui`) and set
`KESTIC_AGENT_LANE` per instance. Without lanes both watchers would start the
lowest free issue, which is the same one. An issue without a lane label is
started by no laned watcher.

```bash
systemctl --user daemon-reload && systemctl --user enable --now kestic-agent-watch@kestic-agent-2.timer
```

Stories of different milestones touch some of the same files (D-Bus API, `po`
catalogue, test lists); the conflicts come when the second integration branch
merges `main` after the first one landed there.

No ready-made tool fits: reacting to issue events with GitHub Actions needs
either a self-hosted runner on this machine, which GitHub advises against for
public repositories because pull requests from forks can run code on it, or the
agent on GitHub's runners with an API key instead of this container; webhooks
need an endpoint reachable from GitHub. A timer and `gh` need neither.

## Dev Container

[devcontainer.json](devcontainer.json) describes the same container for tools
that support the Dev Container standard (VS Code, JetBrains, the devcontainer
CLI) with Podman as the container engine. The firewall and the token directory
come along; the token comes from the host with
`KESTIC_AGENT_NAME=<container name> .devcontainer/kestic-agent.sh token`, and the
git author from `KESTIC_AGENT_GIT_NAME` and `KESTIC_AGENT_GIT_EMAIL` in the host
environment. The default CI image tag in it and in the
[Containerfile](Containerfile) must follow `.github/ci-image/tag.sh`;
`kestic-agent.sh build` always uses the current one and warns when the default
is stale.

Run the agent with `kestic-agent.sh`, not through an IDE: Dev Container tools
add host integration that this container is meant to keep out. VS Code, for
example, copies the host's `~/.gitconfig` and forwards the SSH agent, git
credentials and GPG into the container unless switched off in its settings
(`dev.containers.copyGitConfig`, `dev.containers.gitCredentialHelperConfigLocation`
set to `none`, no SSH agent forwarding). Processes started by the tool run as
`kesticci` without capabilities, but outside the entrypoint, so without its
optional `nice` and with the container's bounding set (`no_new_privs` still applies).

## Resources

Measured on a 20-thread laptop (2026-11): `just verify` in the container took
6:56 min from a fresh clone (toolchain already installed) and 2:57 min warm, with
the same 381 tests as on the host; the container's memory peak (including page
cache) was 9–11 GB. Bootstrap of toolchain and test tools in a new home volume:
1:35 min. Disk: image 2.4 GB (including the 2.0 GB CI image), home volume about
6 GB after one build, login volume under 1 MB.

Incremental compilation is on (cargo's default for the dev profile); CI turns
it off because every run starts from a fresh target directory. Measured on the
same laptop under load, 8 cores, building all test targets (2026-11-23): after
a change in `core`, rebuilding the workspace took 12 s with incremental
compilation and 74 s without (`core` alone: 10 s and 24 s). Not adopted, because
they did not help here: `mold` instead of the default `rust-lld` (20 s for the
same loop) and `sccache` (a second cold worktree with a filled cache was no
faster, 270 s against 249 s, since the cache keys contain the worktree's
absolute path, above all for the C++ part of CXX-Qt).

`just verify` compiles with all host cores. The container
runs with a low CPU weight (`--cpu-shares=256`), which keeps the desktop
responsive without slowing the agent on an idle host. Optional limits:
`KESTIC_AGENT_CPUS` (cores; cargo and nextest then use as many jobs),
`KESTIC_AGENT_MEMORY` (default `24g`), `KESTIC_AGENT_NICE` (default 0; with
another value the test that checks restic's niceness fails, because nice adds up).

## Other agents and variations

The container core is backend-agnostic; each variation lives in its own
directory under [agents/](agents/README.md) (`backend.conf`, `install.sh`,
`allowed-domains.txt`, `driver.sh`). Other systems can reuse a shipped
variation (`KESTIC_AGENT_BACKEND=claude` or `KESTIC_AGENT_BACKEND=antigravity`)
or add their own in-tree (`.devcontainer/agents/<name>/`) or out-of-tree
(`KESTIC_AGENT_BACKENDS_DIR=/path/to/agents KESTIC_AGENT_BACKEND=<name>`)
without modifying the core scripts.

```bash
.devcontainer/kestic-agent.sh backends                           # list variations
KESTIC_AGENT_BACKEND=antigravity .devcontainer/kestic-agent.sh build
KESTIC_AGENT_NAME=kestic-agent-2 KESTIC_AGENT_BACKEND=antigravity \
    .devcontainer/kestic-agent.sh login                          # one-time Google OAuth
KESTIC_AGENT_NAME=kestic-agent-2 KESTIC_AGENT_BACKEND=antigravity \
    KESTIC_AGENT_MODEL=gemini-4-carbon-high \
    .devcontainer/kestic-agent.sh start 42 next-release
```

- **Claude Code (`claude`, default):** volume `<name>-claude`
  (`/home/kesticci/.claude`), domains `anthropic.com`, `claude.ai`, `claude.com`.
- **Antigravity CLI (`antigravity`):** volume `<name>-gemini`
  (`/home/kesticci/.gemini`, with `~/.config/antigravity` symlinked inside it so
  file-based OAuth tokens survive a home-volume wipe), explicit subdomains for
  OAuth, model backend and Remote Control in `agents/antigravity/allowed-domains.txt`
  (blocking unrelated Google storage/consumer domains), `altScreenMode=never` for
  tmux scrollback, `artifactReviewPolicy=always-proceed`, and
  `PreInvocation`/`Stop` hooks for turn/idle tracking. Put runtime overrides
  (`KESTIC_AGENT_BACKEND`, `KESTIC_AGENT_MODEL`, `KESTIC_AGENT_EFFORT`, `KESTIC_AGENT_COMPACT_WINDOW`) into
  `~/.config/kestic-agent/watch-<name>.env` so watcher resumes keep them.
- **Additional agents (e.g. Codex CLI):** add a new backend directory following
  [agents/README.md](agents/README.md).
  Tested by [test-kestic-agent-backends.sh](test-kestic-agent-backends.sh) in
  `just verify`.

## Cleaning up

```bash
.devcontainer/kestic-agent.sh clean --yes       # container, image, both volumes (also the login)
podman secret rm kestic-agent-app-key           # the App's key; delete the key on GitHub too
podman rmi ghcr.io/swissbite/kestic-ci:<tag>    # the base image
```

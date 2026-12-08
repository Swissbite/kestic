---
name: kestic-manual-acceptance
description: Structured step-by-step protocol for guiding the human maintainer through docs/spec/manual-acceptance.md on TUXEDO OS / Plasma at the end of a milestone.
---

# Kestic Manual Acceptance Skill

Use this skill whenever the user asks to perform manual acceptance tests or when completing a milestone in `docs/spec/manual-acceptance.md`.

## Core Rules

1. **Never self-check manual ACs:** Leave `- [ ]` open in `docs/spec/manual-acceptance.md` until the user explicitly confirms the observed behavior.
2. **Pre-flight & run header:** Run `just verify`, confirm which binary or `.deb` artifact is needed (`cargo build --bin kestic` or `just deb`) with exact paths, and record the build tag / commit SHA and platform notes (OS, Plasma/Qt, restic version) for the acceptance run.
3. **Never give vague summaries:** The terse bullet lines in `manual-acceptance.md` are not enough for a human tester. For multi-item runs, present an interactive tile checklist as described in [leitstand](../leitstand/SKILL.md) §5.
4. **Triage findings immediately:** Split any problem found during acceptance right away into either an **acceptance blocker** (must be fixed before closing the milestone) or a **follow-up issue** (non-blocking polish or separate scope).

## Step-by-Step Test Card Format

Walk through open items sequentially or in small logical groups (e.g. `.deb`/install checks together, live Plasma/hardware checks together). For **each** AC, provide:

1. **AC-ID & Kurz-Ziel** — what risk or behavior is being verified.
2. **Voraussetzung / Vorbereitung** — e.g. `.deb` installed, test repo path, clean config, or system setting.
3. **Exakte Schritte** — copy-pasteable shell commands and/or exact KDE Plasma click paths (including `kcmshell6 <module>` names where relevant).
4. **Erwartetes Ergebnis** — precisely what should happen (and what should *not* happen, e.g. why the daemon stays out of the tray without `config.toml`).
5. **Klare Rückfrage** — ask for the concrete confirmation, terminal output, or screenshot needed to check off that AC.

## Safety & Cleanup Reminders

- Whenever a test temporarily changes system settings (e.g. PowerDevil sleep timer, notification toggles, local servers, `apt remove`/`purge`), remind the user explicitly to revert them once verified.
- For hardware, network, or recovery tests (e.g. suspend/lid-close during backup, real remote NAS target, fresh-config adoption/recovery), keep instructions strictly isolated to test backups and test repositories so real user data is never risked.

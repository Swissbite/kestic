// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import { EN_SHARED_CHROME } from "./shared-chrome.ts";
import type { ShowcaseTexts } from "./types.ts";

const REPO_URL = "https://github.com/Swissbite/kestic";

export const EN_SHOWCASE: ShowcaseTexts = {
  ...EN_SHARED_CHROME,
  ogLocale: "en_US",
  pageTitle: "Kestic: calm restic backups for KDE Plasma",
  pageDescription:
    "A native KDE Plasma app for encrypted restic backups. Five-step setup, background automation, overwrite previews before restoring, offline recovery kits, and plain restic commands underneath.",
  externalLinkSuffix: "opens in a new tab",
  pageNavLabel: "On this page",
  windowFrame: {
    enlargeLabel: "Enlarge",
    enlargeAriaPrefix: "Enlarge screenshot",
  },
  lightbox: {
    close: "Close",
    previous: "Previous screenshot",
    next: "Next screenshot",
    fullSize: "Full size",
  },
  header: {
    homeAriaLabel: "Kestic home",
    navAriaLabel: "Sections",
    features: "Features",
    plainRestic: "Plain restic",
    install: "Install",
    handbook: "Handbook",
    github: "GitHub",
  },
  nav: {
    intro: "Kestic",
    features: "Everyday backups",
    how: "Plain restic",
    trust: "Security & limits",
    install: "Install",
    status: "Status",
  },
  hero: {
    eyebrow: "Plasma 6 · Kirigami · Plain restic · GPLv3+",
    title: "Back up with restic, without the terminal.",
    lede: "A native KDE Plasma app for encrypted {restic} backups. Pick what to back up and where — Kestic runs schedules in the background, previews overwrites before restoring, and shows every restic command.",
    downloadRelease: "Download {tag} (.deb, amd64)",
    installButton: "Install",
    handbookButton: "Handbook",
    sourceButton: "Source on GitHub",
  },
  features: {
    title: "Everyday backups",
    subtitle:
      "From first backup to recovery on a new computer — built for Plasma, in English and German.",
    chapters: [
      {
        id: "setup",
        short: "Set up",
        title: "Set up in five steps",
        lede: "Go from install to your first encrypted backup in five guided steps.",
        essentials: [
          {
            term: "Ready defaults",
            text: "Backs up your home folder daily at 12:00 — keeping 7 daily, 4 weekly, and 12 monthly snapshots — and skips caches, trash, Downloads, and other file systems.",
          },
          {
            term: "Size estimate first",
            text: "A dry run estimates how many files and bytes your first backup covers before writing anything.",
          },
          {
            term: "Built-in restic download",
            text: "No restic 0.18+ installed? Kestic downloads the official release and checks its PGP signature and SHA-256 checksum.",
          },
        ],
        details: {
          summary: "More: exclude options, source checks, and metadata",
          items: [
            {
              term: "Flexible excludes",
              text: "Skip extra folders, cache directories (--exclude-caches), trash, or files above a size limit — with live rule checks, quick fixes, plain-folder import from Expert Rules, and cleanup of missing excluded folders.",
            },
            {
              term: "Source safety checks",
              text: "Flags overlapping sources on the same destination, excludes a repository inside its own source automatically, and waits until an external source drive is plugged in.",
            },
            {
              term: "Encrypted metadata snapshot",
              text: "Each backup writes a small JSON metadata snapshot (kestic-meta:<id>, containing no passwords or credentials) to the repository so another computer can later take over your setup.",
            },
          ],
        },
        shotId: "setup",
      },
      {
        id: "automate",
        short: "Automate",
        title: "Runs on its own",
        lede: "A background service starts with Plasma and backs up even with the window closed.",
        essentials: [
          {
            term: "Schedules and conditions",
            text: "Run hourly, daily, on chosen weekdays, every few days, or when a USB drive is connected — with optional checks for AC power, unmetered connections, and allowed Wi-Fi. Missed runs catch up after sleep or shutdown.",
          },
          {
            term: "Retention timeline",
            text: "Keep snapshots by count or time period, see which rule keeps each one, and preview removals first.",
          },
          {
            term: "Logs, live errors & maintenance",
            text: "Watch live error counts during active runs, filter run logs by warnings or errors, get Plasma notifications, and run Clean up (prune) and Verify (check) on schedule or on demand.",
          },
        ],
        details: {
          summary: "More: pause, retries, and laptop sleep",
          items: [
            {
              term: "Pause & manual override",
              text: "Pause schedules temporarily (for an hour, until tomorrow, or until resumed) while manual runs remain available, and reach Kestic from the System Tray.",
            },
            {
              term: "Retries, overdue alerts & USB drives",
              text: "Unreachable destinations are retried automatically. Missed network or local schedules raise a persistent Plasma notification once a backup becomes overdue, while unplugged external USB drives stay calm (“Drive not plugged in”) and send a gentle reminder instead (default: 14 days).",
            },
            {
              term: "Laptop sleep & power",
              text: "Inhibits idle sleep while a run is active, interrupts cleanly on lid close so restic releases its lock, and runs scheduled maintenance only on AC power and unmetered networks.",
            },
          ],
        },
        shotId: "automate",
        reverse: true,
      },
      {
        id: "restore",
        short: "Snapshots",
        title: "Restore a file — or a new computer",
        lede: "Recover a single file without touching the rest, or bring your backups to a fresh install.",
        essentials: [
          {
            term: "Browse, search, compare, and mount",
            text: "Browse snapshots folder by folder, mount them read-only in Dolphin (restic mount over FUSE), search across snapshots by name, compare two snapshots, or delete selected snapshots after previewing.",
          },
          {
            term: "Safe overwrite preview",
            text: "Files restore to a new folder by default; restoring in place always previews overwrites first.",
          },
          {
            term: "Recovery kit and new computer",
            text: "Every new destination adds a separate, long recovery passphrase (at least 128 bits) for offline storage (saveable as a file or to removable media with read-back verification, and verifiable anytime via Test Recovery Kit… with optional periodic reminders). On a new computer, connect the destination to restore files or take over your backup setup.",
          },
        ],
        details: {
          summary: "More: conflict modes, kit export, and tray restore",
          items: [
            {
              term: "Explicit conflict modes",
              text: "Every restore passes --overwrite (never, if-newer, if-changed, or always) after previewing affected files, and home folders from another username map to yours at the original location.",
            },
            {
              term: "Offline kit file guard",
              text: "Exported recovery kit text files are written with owner-only 0600 permissions, never overwrite an existing file, and warn if saved inside a backup source folder.",
            },
            {
              term: "Tray & fresh-install entry",
              text: "“Restore Files…” works directly from the System Tray — even on a fresh install with no configured destination, guiding you through connecting an existing repository first.",
            },
          ],
        },
        shotId: "restore",
      },
      {
        id: "destinations",
        short: "Destinations",
        title: "Drives, servers, or cloud",
        lede: "Back up to a local drive, your own server, or cloud storage — backup passwords and backend credentials stay in KWallet (or any Secret Service keyring, such as KeePassXC), never in plain config files.",
        essentials: [
          {
            term: "Local, server, and cloud",
            text: "USB drives, local folders, SFTP with host-key checks, REST, S3, Backblaze B2, Azure, Google Cloud, Swift, and rclone remotes.",
          },
          {
            term: "Keyring storage and isolation",
            text: "Backup passwords and backend credentials stay encrypted in KWallet or any Secret Service keyring — never in config files or command arguments. SFTP uses your SSH keys or ssh-agent, and Kestic strips inherited cloud environment variables so destinations use only their own configured credentials.",
          },
          {
            term: "Flexible, verified restic",
            text: "Use system restic, a custom path, or a Kestic-managed release — verified via PGP signature and SHA-256, and never swapped while a run is active.",
          },
        ],
        details: {
          summary: "More: helper packages, moving repositories, and stale locks",
          items: [
            {
              term: "Helper-package guidance",
              text: "Backends that need an external program (such as rclone) name the Debian package to install and let you re-check in place without losing your entries.",
            },
            {
              term: "Repository ID verification",
              text: "When editing or moving a destination to a new address or path, Kestic checks that the repository ID matches before saving so two repositories can never be mixed by accident.",
            },
            {
              term: "Safe local lock release",
              text: "Releases stale locks left by crashed local processes on this machine (restic unlock), while refusing to release active local runs or locks held by another host.",
            },
          ],
        },
        shotId: "destinations",
        reverse: true,
      },
    ],
  },
  how: {
    title: "Plain restic underneath",
    subtitle:
      "Every action runs plain restic. Use {showCommand} to inspect it, or {copyShell} on a destination to run restic in a terminal without exposing passwords.",
    showCommand: "Show Command",
    copyShellEnvironment: "Copy Shell Environment",
    commandAriaLabel: "Example restic command run by Kestic",
    commandComment: '# What "Back Up Now" runs, as "Show Command" shows it',
    note: "restic fetches the backup password on demand via {envVar} from KWallet (Secret Service) — never via command-line flags.",
    powerPoints: [
      {
        term: "Expert mode",
        text: "Raw restic excludes with rule warnings and one-click fixes for ineffective negations, missing $ before HOME/…, and duplicate or redundant rules (plus importing anchored folders into Excluded Folders and cleaning up missing folders), case-insensitive matching (--iexclude-file), marker files, raw JSON log tooltips, restic terms, and IDs/tags.",
      },
      {
        term: "Existing repositories",
        text: "Connect existing restic repositories; unassigned and orphaned snapshots can be browsed, mounted, and restored read-only, or cleaned up via enabling unassigned-snapshot cleanup on the destination and the guided foreign-snapshot cleanup dialog.",
      },
      {
        term: "Handbook, diagnostics & CLI",
        text: "Press F1 anywhere for the built-in offline and online handbook in English, German, and Swiss German, export redacted diagnostic bundles, or use kestic --help and localized man kestic pages.",
      },
    ],
    architectureSummary: "How the parts work together",
    architectureAriaLabel: "How the parts work together",
    flowSteps: [
      {
        badge: "App",
        title: "Kestic",
        description: "Kirigami window for setup, status, history, and restore.",
      },
      {
        badge: "D-Bus",
        title: "Background service",
        description:
          "Runs scheduled backups in your Plasma session — no root privileges, no systemd timers.",
      },
      {
        badge: "Process",
        title: "restic",
        description:
          "Version 0.18.0 or newer (system or Kestic-managed) handles encryption and transfer.",
      },
      {
        badge: "Repository",
        title: "Destination",
        description: "Standard restic repository, readable anytime without Kestic.",
      },
    ],
  },
  trust: {
    title: "Built to be inspected",
    subtitle: "Documented security boundaries, native accessibility, and explicit current limits.",
    cards: [
      {
        title: "Security & threat model",
        text: "Offline recovery kit (at least 128 bits), staged key rotation tested before removing old keys, verified SFTP host keys, and no secrets in config, logs, or command arguments.",
        label: "Security summary & threat model",
        href: `${REPO_URL}/blob/main/README.md#security-and-threat-model`,
      },
      {
        title: "Keyboard & screen reader",
        text: "Full keyboard navigation, screen-reader labels (Orca), and colors from your Plasma theme.",
        label: "Accessibility statement",
        href: `${REPO_URL}/blob/main/ACCESSIBILITY.md`,
      },
      {
        title: "License & current limits",
        text: "GPL-3.0-or-later, REUSE-compliant. Append-only (immutable) destinations are not supported in v0.10.3.",
        label: "Known limitations",
        href: `${REPO_URL}/blob/main/README.md#known-limitations`,
      },
    ],
  },
  install: {
    title: "Install",
    releaseLead: "Download {tag} and install it with apt, or build the Debian package from source.",
    fallbackLead: "Download a prebuilt Debian package from {releases}, or build it from source.",
    fallbackLeadLink: "GitHub Releases",
    requirements: {
      systemLabel: "System",
      systemValue: "Debian- or Ubuntu-based, amd64. Tested on TUXEDO OS 24.04.",
      desktopLabel: "Desktop",
      desktopValue: "Plasma 6 with KDE Frameworks 6.24 or newer and Qt 6.10 or newer.",
      resticLabel: "restic",
      resticValue: "0.18.0 or newer from the system, or downloaded and verified by Kestic.",
    },
    downloadCommandsAriaLabel: "Commands to download and install Kestic",
    buildCommandsAriaLabel: "Commands to build and install Kestic",
    discoverNote: "Or open the {deb} in Discover, then launch Kestic from the application menu.",
    buildGuide: "Build guide",
    handbook: "Handbook",
    aptHeading: "Automatic updates via APT & KDE Discover:",
    aptBody:
      "Installing the .deb optionally configures the official signed APT repository ({aptUrl}, key {keyring}) via debconf so apt and KDE Discover deliver future updates and full AppStream metadata automatically.",
  },
  status: {
    title: "Release {tag}",
    releaseHighlights: "{tag} release highlights",
    onlineHandbook: "Online handbook",
    openMilestones: "Open milestones",
    releaseHistorySummary: "Release history",
    fallback: {
      title: "Releases",
      summary: "See all published Kestic releases on GitHub.",
      releaseHighlights: "All releases on GitHub",
    },
    releases: {
      "v0.9.0": {
        summary:
          "Languages & German handbook: full German desktop translation with automatic Swiss and Liechtenstein variants, German online and offline handbooks and manual page, a multilingual website, locale-aware numbers, and narrow-layout polish.",
      },
      "v0.9.1": {
        summary:
          "UI polish & small fixes: flicker-free page transitions, immediate run headers and loading states, narrow-window command cards, and a cleaner website translation structure.",
      },
      "v0.9.2": {
        summary:
          "UI polish, accessibility & tray improvements: History Maintenance filter and live log auto-follow, clearer offline-drive and unreachable-service states, System Tray left-click toggle, Ctrl+R / F5 refresh, and improved screen-reader progress announcements.",
      },
      "v0.10.0": {
        summary:
          "USB automation, excludes & reliability: automatic USB plug-in backups with safe-removal protection and Safely Remove eject, recovery kit verification and periodic reminders, exclude-rule checks, import and missing-folder cleanup, live error counts, on-demand maintenance, and automatic child shutdown with lock-release attempt on unexpected exit.",
      },
      "v0.10.1": {
        summary:
          "D-Bus dependency security fix: updates Kestic's D-Bus library (zbus) to 6.9.0 to address RUSTSEC-2026-0724 and harden local D-Bus message handling between the desktop app and the background service.",
      },
      "v0.10.2": {
        summary:
          "Maintenance & reliability improvements: cleaner background service shutdown handling, non-blocking destination connection checks when removing a destination, streamlined internal modules, and expanded automated tests across backup, restore, and desktop workflows.",
      },
      "v0.10.3": {
        summary:
          "Clear prompts & honest status: overall and System Tray status now report destination problems as a warning count, Update Saved Password… lives under Security alongside Change Repository Password… (and inside Change Repository Password) as well as in Edit Connection… when connecting an existing repository, releasing a stale lock asks for confirmation, and saving retention rules asks before proceeding when the preview cannot run.",
      },
    },
    milestones: [
      {
        id: "v0.10.3",
        name: "Clear prompts & honest status",
        scope:
          "Destination problems reported as a warning count in overall and System Tray status, Update Saved Password… available under Security, inside Change Repository Password, and in Edit Connection… when connecting an existing repository, confirmation before releasing stale locks, confirmation before saving retention rules when preview fails, plus USB identifier mismatch and background service reliability fixes.",
        state: "done",
      },
      {
        id: "v0.10.2",
        name: "Maintenance & reliability improvements",
        scope:
          "Cleaner shutdown handling for the background service, non-blocking destination connection checks when removing a destination, streamlined internal modules, and expanded automated tests across backup, restore, and desktop workflows.",
        state: "done",
      },
      {
        id: "v0.10.1",
        name: "D-Bus dependency security fix",
        scope:
          "Updates Kestic's direct zbus dependency to 6.9.0 to address RUSTSEC-2026-0724 (GHSA-pw6x-mf6v-82h4) and harden local D-Bus message handling between the desktop app and the background service.",
        state: "done",
      },
      {
        id: "v0.10.0",
        name: "USB automation, excludes & reliability",
        scope:
          "Automatic USB plug-in backups with minimum interval, calm unplugged status, safe-removal protection, completion notice and Safely Remove eject, Test Recovery Kit… with optional periodic reminders, Exclude Rules checks with quick fixes, plain-folder import and missing-folder cleanup, live error counts, Run Maintenance Now…, and automatic child shutdown with lock-release attempt on unexpected background service exit.",
        state: "done",
      },
      {
        id: "v0.9.2",
        name: "UI polish, accessibility & tray improvements",
        scope:
          "History Maintenance filter and live log auto-follow, last known state with timestamp when the background service is unreachable, offline-drive prompt in Snapshots, System Tray left-click toggle, Ctrl+R / F5 refresh, and screen-reader progress announcements.",
        state: "done",
      },
      {
        id: "v0.9.1",
        name: "UI polish & small fixes",
        scope:
          "Flicker-free page transitions, immediate run headers and loading states, narrow-width command card layout, website translation cleanup, and path-scoped CI checks.",
        state: "done",
      },
      {
        id: "v0.9.0",
        name: "Languages & German handbook",
        scope:
          "Full German interface with automatic Swiss and Liechtenstein variants, single-file translation workflow, German online/offline handbook and man page, multilingual showcase site, locale-aware numbers, and narrow-layout polish.",
        state: "done",
      },
      {
        id: "v0.8.0",
        name: "Mount, excludes & NAS",
        scope:
          "Read-only FUSE mount and Dolphin integration, opt-in unassigned retention and guided foreign-snapshot cleanup, limiting backups to the same file system by default with mount preview, and faster SFTP/network re-probing.",
        state: "done",
      },
      {
        id: "v0.7.1",
        name: "Snapshots & UX polish",
        scope:
          "Snapshots tab, recent snapshot preview and direct last-run link on backup details, multi-select exclude folders, schedule-aware retention timeline, folder-preserving restore, and three-column handbook layout.",
        state: "done",
      },
      {
        id: "M7",
        name: "Updates, help and care",
        scope:
          "Signed APT repository and KDE Discover updates, built-in F1 offline/online handbook, hourly schedules, snapshot deletion, password rotation, recovery kit on removable media, redacted diagnostic export.",
        state: "done",
      },
      {
        id: "M6",
        name: "Onboarding and security",
        scope:
          "Five-step onboarding, recovery kit, new-computer restore, retention timeline, accessibility.",
        state: "done",
      },
      {
        id: "M5",
        name: "Destinations and restic",
        scope: "SFTP, S3, REST, rclone, and verified Kestic-managed restic.",
        state: "done",
      },
      {
        id: "M4",
        name: "Restore",
        scope: "Browse, search, and compare snapshots; safe overwrite preview.",
        state: "done",
      },
      {
        id: "M3",
        name: "Automation",
        scope:
          "Schedules, run conditions, retries, overdue checks, maintenance, sleep handling.",
        state: "done",
      },
      {
        id: "M2",
        name: "Backup configuration",
        scope: "Exclude rules, retention with preview, dry run, source checks.",
        state: "done",
      },
      {
        id: "M1",
        name: "Walking skeleton",
        scope: "First backup end-to-end as an installable .deb package.",
        state: "done",
      },
      {
        id: "M0",
        name: "Spike",
        scope: "CXX-Qt, packaging, Secret Service, translations, System Tray.",
        state: "done",
      },
    ],
  },
  footer: {
    licensePrefix: "Kestic · GPL-3.0-or-later",
    handbook: "Handbook",
    sourceOnGithub: "Source on GitHub",
    builtFromPrefix: "Built from",
    screenshotsNote: "(screenshots rendered by GUI tests).",
    disclaimer:
      "Independent project, not affiliated with KDE e.V. or {restic}. Fonts: Schibsted Grotesk & IBM Plex Mono (OFL 1.1).",
  },
  screenshots: {
    hero: {
      caption: "Overview: backed up, waiting for AC power, or overdue.",
      alt: "Kestic overview with a recovery kit notice banner and three backup cards: Photos overdue with source unavailable, Laptop waiting for AC power, and Home backed up just now.",
    },
    setup: {
      caption: "Setup summary: defaults and dry-run size estimate before the first backup.",
      alt: "Step 5 of 5 Summary in Set Up First Backup showing the backup name, source folder, destination, default schedule and retention, this file system only, estimated backup size, and excluded folders Downloads, Trash, and Cache with a Change button.",
    },
    automate: {
      caption: "Retention timeline: see which rule keeps each snapshot, with details on hover.",
      alt: "Retention settings with the Standard preset of 7 daily, 4 weekly, and 12 monthly snapshots, a color-coded three-lane timeline with a hover callout listing the keeping rules for a snapshot, and a Preview button.",
    },
    restore: {
      caption: "Restore preview warns before overwriting existing files.",
      alt: "Restore dialog set to the original location with overwrite mode Always, warning that existing files will be overwritten and listing the affected file before confirming.",
    },
    destinations: {
      caption: "Add Destination: local drives, folders, SFTP, REST, S3, and rclone backends.",
      alt: "Step 1 of 4 Destination Type in Add Destination listing External Drive / USB, Folder / Other Disk, NAS / Server via SSH, REST Server, Cloud Storage, and Cloud Services via rclone.",
    },
    command: {
      caption: "Show Command: inspect or copy the exact restic command.",
      alt: "Dialog Command · Retention Preview showing the restic forget dry-run command using RESTIC_PASSWORD_COMMAND without secrets, with Copy and Close buttons.",
    },
  },
};

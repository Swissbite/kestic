// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Screenshots shown on the site. The files are not committed: the build copies
// them from the GUI smoke tests (`target/smoke-artifacts/` locally, the
// `smoke-artifacts` artifact in CI). A missing file or a changed size fails the
// build, so the page never shows a stale picture.

/** Region of the screenshot shown on the page, in image pixels. The lightbox shows the whole image. */
export interface Crop {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export interface Screenshot {
  /** File name in the smoke artifact directory. */
  readonly file: string;
  readonly caption: string;
  readonly alt: string;
  readonly width: number;
  readonly height: number;
  readonly crop: Crop;
}

const wide = { width: 1180, height: 740 } as const;

export const heroShot: Screenshot = {
  file: "m3-overview-status-wide-en.png",
  crop: { x: 0, y: 0, width: 980, height: 410 },
  caption: "Overview: one backup overdue, one waiting for AC power, one done.",
  alt: "Kestic overview with three backup cards: one overdue after four missed runs, one backed up just now, and one waiting for AC power.",
  ...wide,
};

/** The pictures next to one group of features: a large one and smaller ones below it. */
export interface FeatureShots {
  readonly main: Screenshot;
  readonly more: readonly Screenshot[];
}

export const chooseShots: FeatureShots = {
  main: {
    file: "m2-dry-run-preview-en.png",
    crop: { x: 580, y: 110, width: 600, height: 280 },
    caption: "Backup preview before the first run.",
    alt: "Backup preview listing the files to back up, their total size, and the estimated data added.",
    ...wide,
  },
  more: [
    {
      file: "m3-page-backup-excludes-en.png",
      crop: { x: 596, y: 120, width: 584, height: 240 },
      caption: "Exclude rules: folders, templates, and expert mode for restic syntax.",
      alt: "Exclude rules page with no excluded folders yet, templates for cache folders, trash folders and large files, and a button to enable expert mode for rules in restic syntax.",
      ...wide,
    },
  ],
};

export const automateShots: FeatureShots = {
  main: {
    file: "m3-schedule-defaults-wide-en.png",
    crop: { x: 580, y: 110, width: 600, height: 260 },
    caption: "Schedule with the next three runs.",
    alt: "Schedule page set to daily at 12:00, listing the next three scheduled runs.",
    ...wide,
  },
  more: [
    {
      file: "m3-conditions-defaults-wide-en.png",
      crop: { x: 590, y: 130, width: 590, height: 270 },
      caption: "Run conditions: power, network, allowed Wi-Fi networks.",
      alt: "Run conditions page with AC power and network required, metered networks unchecked, and a list of Wi-Fi networks.",
      ...wide,
    },
  ],
};

export const restoreShots: FeatureShots = {
  main: {
    file: "m4-restore-browse-wide-en.png",
    crop: { x: 590, y: 110, width: 590, height: 260 },
    caption: "Browse a snapshot and mark what to restore.",
    alt: "Folder list of a snapshot with a breadcrumb, showing files and folders with size and modification date, each with a checkbox.",
    ...wide,
  },
  more: [
    {
      file: "m4-restore-dialog-wide-en-overwrite.png",
      crop: { x: 290, y: 171, width: 600, height: 400 },
      caption: "Restore to the original location only after a preview.",
      alt: "Restore dialog set to the original location with the overwrite mode Always, warning that one file will be overwritten and that this cannot be undone, and listing that file.",
      ...wide,
    },
  ],
};

export const storeShots: FeatureShots = {
  main: {
    file: "m5-destination-types-wide-en.png",
    crop: { x: 155, y: 55, width: 870, height: 580 },
    caption: "Add Destination: the types that are ready, then those that need a program.",
    alt: "First step of Add Destination listing External Drive / USB, Folder / Other Disk, NAS / Server via SSH, REST Server and Cloud Storage as ready, and Cloud Services via rclone under Needs Installation with the package rclone and the command sudo apt install rclone.",
    ...wide,
  },
  more: [
    {
      file: "m5-sftp-trust-dialog-wide-en.png",
      crop: { x: 330, y: 290, width: 520, height: 170 },
      caption: "Confirm an unknown server's key before Kestic trusts it.",
      alt: "Dialog “Trust This Server?” showing the address, key type and SHA256 fingerprint of an unknown SSH server, with the buttons Cancel and Trust Server.",
      ...wide,
    },
  ],
};

export const commandShot: Screenshot = {
  file: "m1-backups-show-cmd.png",
  crop: { x: 300, y: 110, width: 600, height: 420 },
  caption: "Show Command: the restic command of a backup, ready to copy.",
  alt: "Dialog “Command · Documents” for the backup Documents, showing the restic command without passwords and the buttons Close and Copy.",
  ...wide,
};

const featureShots: readonly FeatureShots[] = [chooseShots, automateShots, restoreShots, storeShots];

export const allShots: readonly Screenshot[] = [
  heroShot,
  ...featureShots.flatMap((group) => [group.main, ...group.more]),
  commandShot,
];

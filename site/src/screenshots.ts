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
  /** Breeze Light file name in the smoke artifact directory. */
  readonly file: string;
  /** Breeze Dark file name in the smoke artifact directory. */
  readonly darkFile: string;
  readonly caption: string;
  readonly alt: string;
  readonly width: number;
  readonly height: number;
  readonly crop: Crop;
}

const wide = { width: 1180, height: 740 } as const;

export const heroShot: Screenshot = {
  file: "m6-overview-reasons-wide-en.png",
  darkFile: "m6-overview-reasons-dark-wide-en.png",
  crop: { x: 0, y: 0, width: 1180, height: 576 },
  caption: "Overview: backed up, waiting for AC power, or overdue.",
  alt: "Kestic overview with a recovery kit notice banner and three backup cards: Photos overdue with source unavailable, Laptop waiting for AC power, and Home backed up just now.",
  ...wide,
};

export const setupShot: Screenshot = {
  file: "m6-kit-s01-onboarding-wide-en-step5.png",
  darkFile: "m6-kit-s01-onboarding-dark-wide-en-step5.png",
  crop: { x: 155, y: 55, width: 955, height: 425 },
  caption: "Setup summary: defaults and dry-run size estimate before the first backup.",
  alt: "Step 5 of 5 Summary in Set Up First Backup showing the backup name, source folder, destination, default schedule and retention, this file system only, estimated backup size, and excluded folders Downloads, Trash, and Cache with a Change button.",
  ...wide,
};

export const automateShot: Screenshot = {
  file: "m6-timeline-example-wide-en.png",
  darkFile: "m6-timeline-example-dark-wide-en.png",
  crop: { x: 591, y: 110, width: 589, height: 595 },
  caption: "Retention timeline: see which rule keeps each snapshot, with details on hover.",
  alt: "Retention settings with the Standard preset of 7 daily, 4 weekly, and 12 monthly snapshots, a color-coded three-lane timeline with a hover callout listing the keeping rules for a snapshot, and a Preview button.",
  ...wide,
};

export const restoreShot: Screenshot = {
  file: "m4-restore-dialog-wide-en-overwrite.png",
  darkFile: "m4-restore-dialog-dark-wide-en-overwrite.png",
  crop: { x: 278, y: 150, width: 624, height: 440 },
  caption: "Restore preview warns before overwriting existing files.",
  alt: "Restore dialog set to the original location with overwrite mode Always, warning that existing files will be overwritten and listing the affected file before confirming.",
  ...wide,
};

export const destinationsShot: Screenshot = {
  file: "m5-destination-types-check-again-wide-en.png",
  darkFile: "m5-destination-types-check-again-dark-wide-en.png",
  crop: { x: 155, y: 55, width: 870, height: 455 },
  caption: "Add Destination: local drives, folders, SFTP, REST, S3, and rclone backends.",
  alt: "Step 1 of 4 Destination Type in Add Destination listing External Drive / USB, Folder / Other Disk, NAS / Server via SSH, REST Server, Cloud Storage, and Cloud Services via rclone.",
  ...wide,
};

export const commandShot: Screenshot = {
  file: "m2-retention-wide-en-command.png",
  darkFile: "m2-retention-dark-wide-en-command.png",
  crop: { x: 196, y: 192, width: 788, height: 396 },
  caption: "Show Command: inspect or copy the exact restic command.",
  alt: "Dialog Command · Retention Preview showing the restic forget dry-run command using RESTIC_PASSWORD_COMMAND without secrets, with Copy and Close buttons.",
  ...wide,
};

export const allShots: readonly Screenshot[] = [
  heroShot,
  setupShot,
  automateShot,
  restoreShot,
  destinationsShot,
  commandShot,
];

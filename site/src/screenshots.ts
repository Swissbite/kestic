// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Screenshots shown on the site across all locales. The files are not committed:
// the build copies them from the GUI smoke tests (`target/smoke-artifacts/` locally,
// the `smoke-artifacts` artifact in CI). A missing file or a changed size fails the
// build, so the page never shows a stale picture.

import type { SiteLocale } from "./i18n/de-ch.ts";
import type { LocalizedScreenshotText, ScreenshotId } from "./i18n/types.ts";

/** Region of the screenshot shown on the page, in image pixels. The lightbox shows the whole image. */
export interface Crop {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export interface ScreenshotFiles {
  /** Breeze Light file name in the smoke artifact directory. */
  readonly file: string;
  /** Breeze Dark file name in the smoke artifact directory. */
  readonly darkFile: string;
  /** Optional locale-specific crop override when localized text shifts bounds. */
  readonly crop?: Crop;
}

export interface ScreenshotSpec {
  readonly id: ScreenshotId;
  readonly width: number;
  readonly height: number;
  readonly crop: Crop;
  readonly files: Readonly<Record<SiteLocale, ScreenshotFiles>>;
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

function germanAndSwiss(file: string, darkFile: string): Pick<Record<SiteLocale, ScreenshotFiles>, "de" | "de-ch"> {
  const de: ScreenshotFiles = { file, darkFile };
  // Swiss German reuses the German screenshots until dedicated de_CH wide shots are rendered.
  return { de, "de-ch": de };
}

export const allScreenshotSpecs: readonly ScreenshotSpec[] = [
  {
    id: "hero",
    crop: { x: 0, y: 0, width: 1180, height: 576 },
    ...wide,
    files: {
      en: {
        file: "m6-overview-reasons-wide-en.png",
        darkFile: "m6-overview-reasons-dark-wide-en.png",
      },
      ...germanAndSwiss(
        "m6-overview-reasons-wide-de.png",
        "m6-overview-reasons-dark-wide-de.png",
      ),
    },
  },
  {
    id: "setup",
    crop: { x: 155, y: 55, width: 955, height: 425 },
    ...wide,
    files: {
      en: {
        file: "m6-kit-s01-onboarding-wide-en-step5.png",
        darkFile: "m6-kit-s01-onboarding-dark-wide-en-step5.png",
      },
      ...germanAndSwiss(
        "m6-kit-s01-onboarding-wide-de-step5.png",
        "m6-kit-s01-onboarding-dark-wide-de-step5.png",
      ),
    },
  },
  {
    id: "automate",
    crop: { x: 591, y: 110, width: 589, height: 595 },
    ...wide,
    files: {
      en: {
        file: "m6-timeline-example-wide-en.png",
        darkFile: "m6-timeline-example-dark-wide-en.png",
      },
      ...germanAndSwiss(
        "m6-timeline-example-wide-de.png",
        "m6-timeline-example-dark-wide-de.png",
      ),
    },
  },
  {
    id: "restore",
    crop: { x: 278, y: 150, width: 624, height: 440 },
    ...wide,
    files: {
      en: {
        file: "m4-restore-dialog-wide-en-overwrite.png",
        darkFile: "m4-restore-dialog-dark-wide-en-overwrite.png",
      },
      ...germanAndSwiss(
        "m4-restore-dialog-wide-de-overwrite.png",
        "m4-restore-dialog-dark-wide-de-overwrite.png",
      ),
    },
  },
  {
    id: "destinations",
    crop: { x: 155, y: 55, width: 870, height: 455 },
    ...wide,
    files: {
      en: {
        file: "m5-destination-types-check-again-wide-en.png",
        darkFile: "m5-destination-types-check-again-dark-wide-en.png",
      },
      ...germanAndSwiss(
        "m5-destination-types-check-again-wide-de.png",
        "m5-destination-types-check-again-dark-wide-de.png",
      ),
    },
  },
  {
    id: "command",
    crop: { x: 196, y: 192, width: 788, height: 396 },
    ...wide,
    files: {
      en: {
        file: "m2-retention-wide-en-command.png",
        darkFile: "m2-retention-dark-wide-en-command.png",
      },
      ...germanAndSwiss(
        "m2-retention-wide-de-command.png",
        "m2-retention-dark-wide-de-command.png",
      ),
    },
  },
];

const specById = new Map<ScreenshotId, ScreenshotSpec>(
  allScreenshotSpecs.map((spec) => [spec.id, spec]),
);

export function getScreenshot(
  id: ScreenshotId,
  locale: SiteLocale,
  texts: Readonly<Record<ScreenshotId, LocalizedScreenshotText>>,
): Screenshot {
  const spec = specById.get(id);
  if (spec === undefined) {
    throw new Error(`Unknown screenshot id: ${id}`);
  }
  const localizedFiles = spec.files[locale];
  const localizedText = texts[id];
  return {
    file: localizedFiles.file,
    darkFile: localizedFiles.darkFile,
    caption: localizedText.caption,
    alt: localizedText.alt,
    width: spec.width,
    height: spec.height,
    crop: localizedFiles.crop ?? spec.crop,
  };
}

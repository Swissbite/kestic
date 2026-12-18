// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Copies the screenshots listed in `src/screenshots.ts` for all locales from the
// GUI smoke artifacts into `public/screenshots/` before dev or build. Only listed
// PNGs are read; nothing from the artifact directory is executed.
//
// A screenshot that is missing or does not match the manifest fails the build.
// With KESTIC_SCREENSHOTS_ALLOW_MISSING=true (builds of pull requests, which
// take the screenshots of main while the manifest may already name new ones)
// the problems are only warnings and the matching screenshots are copied.

import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";
import type { SiteLocale } from "../i18n/de-ch.ts";
import { allScreenshotSpecs, type Crop, type ScreenshotSpec } from "../screenshots.ts";

const PNG_SIGNATURE = "89504e470d0a1a0a";
const LOCALES: readonly SiteLocale[] = ["en", "de", "de-ch"];

export interface ScreenshotCheckEntry {
  readonly file: string;
  readonly width: number;
  readonly height: number;
  readonly crop: Crop;
}

export interface ScreenshotValidationResult {
  readonly entries: readonly ScreenshotCheckEntry[];
  readonly problems: readonly string[];
  readonly usableFiles: readonly string[];
}

function pngSize(path: string): { width: number; height: number } | null {
  const header = readFileSync(path).subarray(0, 24);
  if (header.length < 24 || header.subarray(0, 8).toString("hex") !== PNG_SIGNATURE) {
    return null;
  }
  return { width: header.readUInt32BE(16), height: header.readUInt32BE(20) };
}

function problemWith(entry: ScreenshotCheckEntry, sourceDir: string): string | null {
  const path = join(sourceDir, entry.file);
  if (!existsSync(path)) {
    return `${entry.file}: missing`;
  }
  const size = pngSize(path);
  if (size === null) {
    return `${entry.file}: not a PNG file`;
  }
  if (size.width !== entry.width || size.height !== entry.height) {
    return `${entry.file}: ${size.width}x${size.height}, manifest says ${entry.width}x${entry.height}`;
  }
  const { x, y, width, height } = entry.crop;
  if (x < 0 || y < 0 || width <= 0 || height <= 0 || x + width > entry.width || y + height > entry.height) {
    return `${entry.file}: crop ${x},${y} ${width}x${height} lies outside the image`;
  }
  return null;
}

export function collectScreenshotEntries(
  specs: readonly ScreenshotSpec[],
): readonly ScreenshotCheckEntry[] {
  const entries: ScreenshotCheckEntry[] = [];
  for (const spec of specs) {
    for (const locale of LOCALES) {
      const files = spec.files[locale];
      const crop = files.crop ?? spec.crop;
      entries.push({ file: files.file, width: spec.width, height: spec.height, crop });
      entries.push({ file: files.darkFile, width: spec.width, height: spec.height, crop });
    }
  }
  return entries;
}

export function validateScreenshots(
  specs: readonly ScreenshotSpec[],
  sourceDir: string,
): ScreenshotValidationResult {
  const entries = collectScreenshotEntries(specs);
  const problems: string[] = [];
  const candidateFiles = new Set<string>();
  const failedFiles = new Set<string>();
  const checkedProblems = new Map<string, string | null>();

  for (const entry of entries) {
    const key = `${entry.file}:${entry.width}x${entry.height}:${entry.crop.x},${entry.crop.y},${entry.crop.width}x${entry.crop.height}`;
    let problem = checkedProblems.get(key);
    if (problem === undefined) {
      problem = problemWith(entry, sourceDir);
      checkedProblems.set(key, problem);
    }
    if (problem !== null) {
      problems.push(problem);
      failedFiles.add(entry.file);
    } else {
      candidateFiles.add(entry.file);
    }
  }

  return {
    entries,
    problems,
    usableFiles: Array.from(candidateFiles).filter((file) => !failedFiles.has(file)),
  };
}

export function syncScreenshots(
  specs: readonly ScreenshotSpec[],
  sourceDir: string,
  targetDir: string,
  allowMissing: boolean,
  onWarn?: (message: string) => void,
): { readonly copiedCount: number; readonly uniqueCount: number } {
  const { problems, usableFiles } = validateScreenshots(specs, sourceDir);
  const uniqueProblems = Array.from(new Set(problems));
  const uniqueTotal = new Set(collectScreenshotEntries(specs).map((e) => e.file)).size;

  if (uniqueProblems.length > 0) {
    const report = [
      `Screenshots in ${sourceDir} do not match src/screenshots.ts:`,
      ...uniqueProblems.map((problem) => `  - ${problem}`),
    ];
    if (!allowMissing) {
      throw new Error(
        [
          ...report,
          "Run `just smoke` / `just verify`, or point KESTIC_SCREENSHOTS_DIR at the smoke-artifacts directory.",
        ].join("\n"),
      );
    }
    onWarn?.([...report, "KESTIC_SCREENSHOTS_ALLOW_MISSING=true: building without them."].join("\n"));
  }

  rmSync(targetDir, { recursive: true, force: true });
  mkdirSync(targetDir, { recursive: true });
  for (const file of usableFiles) {
    copyFileSync(join(sourceDir, file), join(targetDir, file));
  }
  return { copiedCount: usableFiles.length, uniqueCount: uniqueTotal };
}

export default function screenshots(): AstroIntegration {
  return {
    name: "kestic-screenshots",
    hooks: {
      "astro:config:setup": ({ command, config, logger }) => {
        if (command === "preview") {
          // Preview serves the finished `dist/`; nothing to copy.
          return;
        }
        const siteRoot = fileURLToPath(config.root);
        const fromEnv = process.env["KESTIC_SCREENSHOTS_DIR"];
        const sourceDir =
          fromEnv !== undefined && fromEnv !== ""
            ? isAbsolute(fromEnv)
              ? fromEnv
              : resolve(siteRoot, fromEnv)
            : resolve(siteRoot, "..", "target", "smoke-artifacts");

        const targetDir = join(fileURLToPath(config.publicDir), "screenshots");
        const allowMissing = process.env["KESTIC_SCREENSHOTS_ALLOW_MISSING"] === "true";
        const { copiedCount, uniqueCount } = syncScreenshots(
          allScreenshotSpecs,
          sourceDir,
          targetDir,
          allowMissing,
          (msg) => logger.warn(msg),
        );
        logger.info(`copied ${copiedCount} of ${uniqueCount} unique screenshots from ${sourceDir}`);
      },
    },
  };
}

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Flattens Astro's `dist-offline/docs/*`, `dist-offline/de/docs/*`, and `dist-offline/de-ch/docs/*`
// output into `dist-offline/`, `dist-offline/de/`, and `dist-offline/de-ch/` and validates that the
// resulting offline handbook is 100% self-contained for `file://` browsing.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";
import {
  assertSwissOrthography,
  extractUiTextAttributes,
  extractVisibleProse,
} from "../i18n/de-ch.ts";
import { scanHtml, stripScriptsAndStyles } from "../i18n/html-scan.ts";
import { verifyThemeToggleAndViewTransition } from "./site-i18n-verify.ts";

const BASE_REQUIRED_OFFLINE_PAGES: readonly string[] = [
  "index.html",
  "explanation/concepts/index.html",
  "guides/first-backup/index.html",
  "guides/restore-files/index.html",
  "guides/new-computer/index.html",
  "guides/destinations/index.html",
  "guides/exclude-rules/index.html",
  "guides/schedule-and-retention/index.html",
  "guides/delete-snapshots/index.html",
  "guides/custom-certificate/index.html",
  "troubleshooting/index.html",
  "reference/known-limitations/index.html",
  "faq/index.html",
];

export const REQUIRED_OFFLINE_PAGES: readonly string[] = [
  ...BASE_REQUIRED_OFFLINE_PAGES,
  ...BASE_REQUIRED_OFFLINE_PAGES.map((page) => `de/${page}`),
  ...BASE_REQUIRED_OFFLINE_PAGES.map((page) => `de-ch/${page}`),
];

function collectFiles(root: string, dir: string, out: string[]): void {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      collectFiles(root, full, out);
    } else if (entry.isFile()) {
      out.push(path.relative(root, full).replaceAll(path.sep, "/"));
    }
  }
}

function extractIds(htmlWithoutScripts: string, relPath: string): Set<string> {
  const ids = new Set<string>();
  const emptyAnchorRe = /<a\b([^>]*)>\s*<\/a>/gi;
  for (const match of htmlWithoutScripts.matchAll(emptyAnchorRe)) {
    if (/\bid\s*=/i.test(match[1] ?? "")) {
      throw new Error(`${relPath}: empty <a id=...> anchor is forbidden`);
    }
  }
  const idRe = /\bid\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/gi;
  for (const match of htmlWithoutScripts.matchAll(idRe)) {
    const id = match[1] ?? match[2] ?? match[3] ?? "";
    if (id === "") {
      throw new Error(`${relPath}: empty id="" attribute is forbidden`);
    }
    if (ids.has(id)) {
      throw new Error(`${relPath}: duplicate id="${id}"`);
    }
    ids.add(id);
  }
  return ids;
}

function extractH2Ids(strippedHtml: string): Set<string> {
  const ids = new Set<string>();
  const idAttrRe = /(?:^|\s)id\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/i;
  scanHtml(strippedHtml, {
    rawInlineTags: new Set(["code", "pre"]),
    onTag: (rawTag, tagName, isClosing, inRawInline) => {
      if (inRawInline || isClosing || tagName !== "h2") {
        return;
      }
      const match = rawTag.match(idAttrRe);
      const id = match?.[1] ?? match?.[2] ?? match?.[3] ?? "";
      if (id !== "") {
        ids.add(id);
      }
    },
  });
  return ids;
}

function assertNoForbiddenMarkup(rawHtml: string, relPath: string): void {
  if (/<script\b[^>]*\btype\s*=\s*["']?module\b/i.test(rawHtml)) {
    throw new Error(`${relPath}: <script type="module"> is forbidden in offline HTML`);
  }
  if (/<script\b[^>]*\bsrc\s*=/i.test(rawHtml)) {
    throw new Error(`${relPath}: external <script src=...> is forbidden in offline HTML`);
  }
  if (/<link\b[^>]*\brel\s*=\s*["']?stylesheet\b/i.test(rawHtml)) {
    throw new Error(`${relPath}: external stylesheet link is forbidden in offline HTML`);
  }
  if (rawHtml.includes("/_astro/")) {
    throw new Error(`${relPath}: root-relative /_astro/ path is forbidden in offline HTML`);
  }

  const stripped = stripScriptsAndStyles(rawHtml);
  const rootRelAttrRe =
    /\b(?:href|src|action|data-light-src|data-dark-src)\s*=\s*(?:"(\/[^"]*)"|'(\/[^']*)'|(\/[^\s"'=<>`]+))/gi;
  for (const match of stripped.matchAll(rootRelAttrRe)) {
    const val = match[1] ?? match[2] ?? match[3] ?? "";
    throw new Error(`${relPath}: root-relative URL '${val}' is forbidden in offline HTML`);
  }
  if (/\bdata-lang-choice\s*=/i.test(stripped)) {
    throw new Error(`${relPath}: data-lang-choice attribute is forbidden in offline HTML`);
  }

  const rootRelCssUrlRe = /url\(\s*["']?(\/[^)"']+)["']?\s*\)/gi;
  for (const match of rawHtml.matchAll(rootRelCssUrlRe)) {
    const val = match[1] ?? "";
    throw new Error(`${relPath}: root-relative CSS url('${val}') is forbidden in offline HTML`);
  }

  assertNoBrokenEmphasis(rawHtml, relPath);
}

function assertNoBrokenEmphasis(rawHtml: string, relPath: string): void {
  let emDepth = 0;
  let lastTextEndedWithStar = false;
  let checkLeadingStarAfterEmClose = false;
  scanHtml(rawHtml, {
    rawInlineTags: new Set(["code", "pre"]),
    onText(chunk, inRawInline) {
      if (inRawInline) {
        lastTextEndedWithStar = false;
        checkLeadingStarAfterEmClose = false;
        return;
      }
      if (chunk.includes("**")) {
        throw new Error(`${relPath}: broken emphasis marker '**' in prose`);
      }
      if (checkLeadingStarAfterEmClose && chunk.startsWith("*")) {
        throw new Error(`${relPath}: broken emphasis marker '*' after </em>`);
      }
      checkLeadingStarAfterEmClose = false;
      lastTextEndedWithStar = chunk.endsWith("*");
    },
    onTag(_rawTag, tagName, isClosing, inRawInline) {
      if (inRawInline) {
        return;
      }
      if (tagName === "em") {
        if (!isClosing) {
          if (lastTextEndedWithStar) {
            throw new Error(`${relPath}: broken emphasis marker '*' before <em>`);
          }
          emDepth += 1;
          if (emDepth > 1) {
            throw new Error(`${relPath}: nested <em> tag indicates broken Markdown emphasis`);
          }
        } else {
          emDepth = Math.max(0, emDepth - 1);
          checkLeadingStarAfterEmClose = true;
        }
      } else {
        checkLeadingStarAfterEmClose = false;
      }
      lastTextEndedWithStar = false;
    },
  });
}

function verifyLinksInFile(
  relPath: string,
  htmlWithoutScripts: string,
  outDir: string,
  pageIds: Map<string, Set<string>>,
): void {
  const linkRe = /<a\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/gi;
  for (const match of htmlWithoutScripts.matchAll(linkRe)) {
    const href = (match[1] ?? match[2] ?? match[3] ?? "").trim();
    if (href === "") {
      throw new Error(`${relPath}: empty href in <a>`);
    }
    if (
      href.startsWith("http://") ||
      href.startsWith("https://") ||
      href.startsWith("mailto:") ||
      href.startsWith("data:")
    ) {
      continue;
    }
    if (href.startsWith("/")) {
      throw new Error(`${relPath}: root-relative link '${href}' is forbidden in offline HTML`);
    }
    if (href.startsWith("#")) {
      const anchor = href.slice(1);
      const ids = pageIds.get(relPath);
      if (anchor === "" || ids === undefined || !ids.has(anchor)) {
        throw new Error(`${relPath}: dead same-page anchor '${href}'`);
      }
      continue;
    }

    const hashIdx = href.indexOf("#");
    const pathPart = hashIdx === -1 ? href : href.slice(0, hashIdx);
    const anchor = hashIdx === -1 ? "" : href.slice(hashIdx + 1);
    if (pathPart !== "index.html" && !pathPart.endsWith("/index.html")) {
      throw new Error(`${relPath}: offline relative link '${href}' must end in index.html`);
    }

    const resolvedTarget = path.resolve(outDir, path.dirname(relPath), pathPart);
    if (
      !resolvedTarget.startsWith(outDir + path.sep) &&
      resolvedTarget !== path.join(outDir, "index.html")
    ) {
      throw new Error(`${relPath}: link '${href}' escapes offline docs root`);
    }
    const targetRel = path.relative(outDir, resolvedTarget).replaceAll(path.sep, "/");
    const targetIds = pageIds.get(targetRel);
    if (targetIds === undefined) {
      throw new Error(`${relPath}: broken relative link '${href}' (missing ${targetRel})`);
    }
    if (hashIdx !== -1 && (anchor === "" || !targetIds.has(anchor))) {
      throw new Error(`${relPath}: dead anchor '#${anchor}' in link '${href}'`);
    }
  }
}

export function verifyOfflineHtmlDir(outDirInput: string): void {
  const outDir = path.resolve(outDirInput);
  if (!fs.existsSync(outDir)) {
    throw new Error(`Offline docs directory does not exist: ${outDir}`);
  }

  const allFiles: string[] = [];
  collectFiles(outDir, outDir, allFiles);
  allFiles.sort();

  const fileSet = new Set(allFiles);
  for (const required of REQUIRED_OFFLINE_PAGES) {
    if (!fileSet.has(required)) {
      throw new Error(`Missing required offline handbook page: ${required}`);
    }
  }
  for (const rel of allFiles) {
    if (!rel.endsWith(".html")) {
      throw new Error(`Unexpected non-HTML asset in offline handbook output: ${rel}`);
    }
  }

  const rawByPage = new Map<string, string>();
  const strippedByPage = new Map<string, string>();
  const pageIds = new Map<string, Set<string>>();
  const h2IdsByPage = new Map<string, Set<string>>();

  for (const rel of allFiles) {
    const rawHtml = fs.readFileSync(path.join(outDir, rel), "utf8");
    const expectedLang = rel.startsWith("de-ch/")
      ? "de-CH"
      : rel.startsWith("de/")
        ? "de"
        : "en";
    if (!new RegExp(`<html\\b[^>]*\\blang="${expectedLang}"(?=[\\s>])`).test(rawHtml)) {
      throw new Error(`${rel}: offline HTML must declare <html lang="${expectedLang}">`);
    }
    assertNoForbiddenMarkup(rawHtml, rel);
    rawByPage.set(rel, rawHtml);
    const stripped = stripScriptsAndStyles(rawHtml);
    strippedByPage.set(rel, stripped);
    pageIds.set(rel, extractIds(stripped, rel));
    h2IdsByPage.set(rel, extractH2Ids(stripped));
    if (rel.startsWith("de-ch/")) {
      assertSwissOrthography(extractVisibleProse(rawHtml), `${rel} prose`);
      assertSwissOrthography(extractUiTextAttributes(rawHtml).join("\n"), `${rel} attributes`);
    }
  }

  for (const [rel, stripped] of strippedByPage) {
    verifyLinksInFile(rel, stripped, outDir, pageIds);
  }

  for (const rel of allFiles) {
    if (!rel.startsWith("de-ch/")) {
      continue;
    }
    const deRel = `de/${rel.slice("de-ch/".length)}`;
    const deH2 = h2IdsByPage.get(deRel) ?? new Set<string>();
    const deChH2 = h2IdsByPage.get(rel) ?? new Set<string>();
    for (const id of deH2) {
      if (!deChH2.has(id)) {
        throw new Error(`${rel}: missing <h2 id="${id}"> anchor present in ${deRel}`);
      }
    }
    for (const id of deChH2) {
      if (!deH2.has(id)) {
        throw new Error(`${rel}: unexpected <h2 id="${id}"> anchor absent in ${deRel}`);
      }
    }
  }

  for (const [rel, rawHtml] of rawByPage) {
    verifyThemeToggleAndViewTransition(rawHtml, rel);
  }
}

export default function docsOffline(): AstroIntegration {
  return {
    name: "kestic-docs-offline",
    hooks: {
      "astro:config:setup": ({ updateConfig }) => {
        process.env["KESTIC_DOCS_OFFLINE"] = "1";
        updateConfig({
          vite: {
            plugins: [
              {
                name: "kestic-offline-no-fonts",
                enforce: "pre",
                resolveId(source) {
                  if (source.endsWith("docs-fonts.css") || source.startsWith("@fontsource/")) {
                    return "\0kestic-empty-fonts.css";
                  }
                  return null;
                },
                load(id) {
                  if (id === "\0kestic-empty-fonts.css") {
                    return "";
                  }
                  return null;
                },
              },
            ],
          },
        });
      },
      "astro:build:done": ({ dir, logger }) => {
        const outDir = path.resolve(fileURLToPath(dir));
        const docsDir = path.join(outDir, "docs");
        const deDocsDir = path.join(outDir, "de", "docs");
        const deChDocsDir = path.join(outDir, "de-ch", "docs");
        if (!fs.existsSync(docsDir)) {
          throw new Error(`Offline build did not emit English handbook pages under ${docsDir}`);
        }
        if (!fs.existsSync(deDocsDir)) {
          throw new Error(`Offline build did not emit German handbook pages under ${deDocsDir}`);
        }
        if (!fs.existsSync(deChDocsDir)) {
          throw new Error(`Offline build did not emit Swiss German handbook pages under ${deChDocsDir}`);
        }
        const stagingName = `.__docs_tmp_${process.pid}`;
        const staging = path.join(outDir, stagingName);
        fs.rmSync(staging, { recursive: true, force: true });
        try {
          fs.renameSync(docsDir, staging);
          fs.renameSync(deDocsDir, path.join(staging, "de"));
          fs.renameSync(deChDocsDir, path.join(staging, "de-ch"));
          for (const entry of fs.readdirSync(outDir)) {
            if (entry !== stagingName) {
              fs.rmSync(path.join(outDir, entry), { recursive: true, force: true });
            }
          }
          for (const entry of fs.readdirSync(staging)) {
            fs.renameSync(path.join(staging, entry), path.join(outDir, entry));
          }
        } finally {
          fs.rmSync(staging, { recursive: true, force: true });
        }

        verifyOfflineHtmlDir(outDir);
        logger.info(`verified ${REQUIRED_OFFLINE_PAGES.length} self-contained offline handbook pages in ${outDir}`);
      },
    },
  };
}

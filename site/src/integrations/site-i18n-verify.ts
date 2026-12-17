// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Post-build verification for the multilingual online showcase site:
// checks that EN, DE, and DE-CH routes, hreflang links, root-only language
// detection script, Swiss German orthography, and cross-locale handbook links
// are all present and consistent in `dist/`.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";

function readRequiredHtml(outDir: string, rel: string): string {
  const full = path.join(outDir, rel);
  if (!fs.existsSync(full)) {
    throw new Error(`Missing built showcase/docs page: ${rel}`);
  }
  return fs.readFileSync(full, "utf8");
}

function findTagEnd(html: string, from: number): number {
  let quote = "";
  for (let i = from; i < html.length; i += 1) {
    const ch = html[i] ?? "";
    if (quote !== "") {
      if (ch === quote) {
        quote = "";
      }
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === ">") {
      return i;
    }
  }
  return -1;
}

function extractVisibleProse(html: string): string {
  const lowerHtml = html.replace(/[A-Z]/g, (ch) => ch.toLowerCase());
  const skipTags = new Set(["script", "style", "pre", "code"]);
  const skipStack: string[] = [];
  let prose = "";
  let cursor = 0;

  while (cursor < html.length) {
    const lt = html.indexOf("<", cursor);
    if (lt === -1) {
      if (skipStack.length === 0) {
        prose += html.slice(cursor);
      }
      break;
    }
    if (lt > cursor && skipStack.length === 0) {
      prose += html.slice(cursor, lt);
    }
    if (html.startsWith("<!--", lt)) {
      const commentEnd = html.indexOf("-->", lt + 4);
      cursor = commentEnd === -1 ? html.length : commentEnd + 3;
      continue;
    }
    const closeGt = findTagEnd(html, lt + 1);
    if (closeGt === -1) {
      break;
    }
    const inner = lowerHtml.slice(lt + 1, closeGt).trim();
    const isClosing = inner.startsWith("/");
    const namePart = isClosing ? inner.slice(1).trimStart() : inner;
    let nameEnd = 0;
    while (nameEnd < namePart.length && /[a-z0-9:-]/.test(namePart[nameEnd] ?? "")) {
      nameEnd += 1;
    }
    const tagName = namePart.slice(0, nameEnd);
    if (skipTags.has(tagName)) {
      if (isClosing) {
        const idx = skipStack.lastIndexOf(tagName);
        if (idx !== -1) {
          skipStack.splice(idx, 1);
        }
      } else if (!inner.endsWith("/")) {
        skipStack.push(tagName);
      }
    }
    cursor = closeGt + 1;
  }
  return prose;
}

export function verifyOnlineSiteOutput(outDir: string): void {
  const pages: readonly {
    readonly rel: string;
    readonly htmlLang: string;
    readonly expectRedirectScript: boolean;
  }[] = [
    { rel: "index.html", htmlLang: "en", expectRedirectScript: true },
    { rel: "de/index.html", htmlLang: "de", expectRedirectScript: false },
    { rel: "de-ch/index.html", htmlLang: "de-CH", expectRedirectScript: false },
  ];

  const expectedAlternates = [
    'hreflang="en" href="https://swissbite.github.io/kestic/"',
    'hreflang="de" href="https://swissbite.github.io/kestic/de/"',
    'hreflang="de-CH" href="https://swissbite.github.io/kestic/de-ch/"',
    'hreflang="x-default" href="https://swissbite.github.io/kestic/"',
  ];

  for (const page of pages) {
    const html = readRequiredHtml(outDir, page.rel);
    if (!html.includes(`<html lang="${page.htmlLang}">`)) {
      throw new Error(`${page.rel}: expected <html lang="${page.htmlLang}">`);
    }
    for (const alt of expectedAlternates) {
      if (!html.includes(alt)) {
        throw new Error(`${page.rel}: missing alternate link ${alt}`);
      }
    }
    const hasRedirect = html.includes("location.replace(");
    if (page.expectRedirectScript && (!hasRedirect || !html.includes("kestic-lang"))) {
      throw new Error(`${page.rel}: missing root browser-language redirect script`);
    }
    if (!page.expectRedirectScript && hasRedirect) {
      throw new Error(`${page.rel}: localized showcase page must not contain root redirect script`);
    }
  }

  const deChShowcase = readRequiredHtml(outDir, "de-ch/index.html");
  const deChProse = extractVisibleProse(deChShowcase);
  if (deChProse.includes("ß") || deChProse.includes("„") || deChProse.includes("“")) {
    throw new Error("de-ch/index.html: Swiss German prose still contains ß or „/“");
  }

  const enDocs = readRequiredHtml(outDir, "docs/index.html");
  if (!enDocs.includes('href="/kestic/"')) {
    throw new Error("docs/index.html: missing cross-link back to /kestic/");
  }
  const deDocs = readRequiredHtml(outDir, "de/docs/index.html");
  if (!deDocs.includes('href="/kestic/de/"')) {
    throw new Error("de/docs/index.html: missing cross-link back to /kestic/de/");
  }
  const deChDocs = readRequiredHtml(outDir, "de-ch/docs/index.html");
  if (!deChDocs.includes('href="/kestic/de-ch/"')) {
    throw new Error("de-ch/docs/index.html: missing cross-link back to /kestic/de-ch/");
  }
}

export default function siteI18nVerify(): AstroIntegration {
  return {
    name: "kestic-site-i18n-verify",
    hooks: {
      "astro:build:done": ({ dir, logger }) => {
        const outDir = path.resolve(fileURLToPath(dir));
        verifyOnlineSiteOutput(outDir);
        logger.info(`verified EN, DE, and DE-CH showcase & handbook routes in ${outDir}`);
      },
    },
  };
}

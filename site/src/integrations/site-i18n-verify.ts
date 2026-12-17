// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Post-build verification for the multilingual online showcase site:
// checks EN, DE, and DE-CH routes, hreflang links, localized UI components,
// no-JS static link/toggle fallbacks, root-only language detection script,
// Swiss German orthography, and bidirectional showcase <-> handbook cross-links.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";
import type { SiteLocale } from "../i18n/de-ch.ts";

function readRequiredHtml(outDir: string, rel: string): string {
  const full = path.join(outDir, rel);
  if (!fs.existsSync(full)) {
    throw new Error(`Missing built showcase/docs page: ${rel}`);
  }
  return fs.readFileSync(full, "utf8");
}

function collectHtmlFiles(dir: string, root: string = dir, out: string[] = []): string[] {
  if (!fs.existsSync(dir)) {
    return out;
  }
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      collectHtmlFiles(full, root, out);
    } else if (entry.isFile() && entry.name.endsWith(".html")) {
      out.push(path.relative(root, full).replaceAll(path.sep, "/"));
    }
  }
  return out;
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

function extractUiTextAttributes(html: string): string[] {
  const out: string[] = [];
  let cursor = 0;
  while (cursor < html.length) {
    const lt = html.indexOf("<", cursor);
    if (lt === -1) {
      break;
    }
    if (html.startsWith("<!--", lt)) {
      const end = html.indexOf("-->", lt + 4);
      cursor = end === -1 ? html.length : end + 3;
      continue;
    }
    const closeGt = findTagEnd(html, lt + 1);
    if (closeGt === -1) {
      break;
    }
    const tag = html.slice(lt + 1, closeGt);
    for (const attr of ["aria-label", "title", "alt", "data-caption", "data-action-auto", "data-action-light", "data-action-dark"]) {
      const needle = `${attr}="`;
      let pos = tag.indexOf(needle);
      while (pos !== -1) {
        const valStart = pos + needle.length;
        const valEnd = tag.indexOf('"', valStart);
        if (valEnd !== -1) {
          out.push(tag.slice(valStart, valEnd));
        }
        pos = tag.indexOf(needle, valStart);
      }
    }
    cursor = closeGt + 1;
  }
  return out;
}

function assertSwissOrthography(text: string, where: string): void {
  if (text.includes("ß") || text.includes("„") || text.includes("“")) {
    throw new Error(`${where}: Swiss German text still contains ß or „/“`);
  }
  if (/\d\s+%/.test(text)) {
    throw new Error(`${where}: Swiss German text still contains spaced percentage`);
  }
}

export function verifyOnlineSiteOutput(outDir: string): void {
  const pages: readonly {
    readonly locale: SiteLocale;
    readonly rel: string;
    readonly htmlLang: string;
    readonly expectRedirectScript: boolean;
    readonly expectedHandbookHref: string;
    readonly expectedComponentStrings: readonly string[];
    readonly forbiddenEnglishFallbacks: readonly string[];
  }[] = [
    {
      locale: "en",
      rel: "index.html",
      htmlLang: "en",
      expectRedirectScript: true,
      expectedHandbookHref: 'href="/kestic/docs/"',
      expectedComponentStrings: ["Theme:", "Enlarge", "Full size", "On this page", "opens in a new tab"],
      forbiddenEnglishFallbacks: [],
    },
    {
      locale: "de",
      rel: "de/index.html",
      htmlLang: "de",
      expectRedirectScript: false,
      expectedHandbookHref: 'href="/kestic/de/docs/"',
      expectedComponentStrings: ["Design:", "Vergrößern", "Originalgröße", "Auf dieser Seite", "öffnet in neuem Tab"],
      forbiddenEnglishFallbacks: ["opens in a new tab", "Theme: ", "Full size", "On this page"],
    },
    {
      locale: "de-ch",
      rel: "de-ch/index.html",
      htmlLang: "de-CH",
      expectRedirectScript: false,
      expectedHandbookHref: 'href="/kestic/de-ch/docs/"',
      expectedComponentStrings: ["Design:", "Vergrössern", "Originalgrösse", "Auf dieser Seite", "öffnet in neuem Tab"],
      forbiddenEnglishFallbacks: ["opens in a new tab", "Theme: ", "Full size", "On this page"],
    },
  ];

  const expectedAlternates = [
    'hreflang="en" href="https://swissbite.github.io/kestic/"',
    'hreflang="de" href="https://swissbite.github.io/kestic/de/"',
    'hreflang="de-CH" href="https://swissbite.github.io/kestic/de-ch/"',
    'hreflang="x-default" href="https://swissbite.github.io/kestic/"',
  ];

  const expectedStaticSwitcherLinks = [
    'href="/kestic/"',
    'href="/kestic/de/"',
    'href="/kestic/de-ch/"',
    'data-lang-choice="en"',
    'data-lang-choice="de"',
    'data-lang-choice="de-ch"',
  ];

  for (const page of pages) {
    const html = readRequiredHtml(outDir, page.rel);

    // AC-M9-217-1 (c): <html lang> and all 4 <link rel="alternate" hreflang=...>
    if (!html.includes(`<html lang="${page.htmlLang}">`)) {
      throw new Error(`${page.rel}: expected <html lang="${page.htmlLang}">`);
    }
    for (const alt of expectedAlternates) {
      if (!html.includes(alt)) {
        throw new Error(`${page.rel}: missing alternate link ${alt}`);
      }
    }

    // AC-M9-217-1 (c): localized UI components (ThemeToggle, WindowFrame, Lightbox, PageNav, ExternalLink)
    for (const expected of page.expectedComponentStrings) {
      if (!html.includes(expected)) {
        throw new Error(`${page.rel}: missing localized component text '${expected}'`);
      }
    }
    for (const forbidden of page.forbiddenEnglishFallbacks) {
      if (html.includes(forbidden)) {
        throw new Error(`${page.rel}: leaked English fallback string '${forbidden}'`);
      }
    }

    // AC-M9-217-3 (a), (c): root-only redirect script
    const hasRedirect = html.includes("location.replace(");
    if (page.expectRedirectScript && (!hasRedirect || !html.includes("kestic-lang"))) {
      throw new Error(`${page.rel}: missing root browser-language redirect script`);
    }
    if (!page.expectRedirectScript && hasRedirect) {
      throw new Error(`${page.rel}: localized showcase page must not contain root redirect script`);
    }

    // AC-M9-217-3 (b) & AC-M9-217-4 (b): works without JS (real static links, hidden toggle, png href)
    for (const linkMarker of expectedStaticSwitcherLinks) {
      if (!html.includes(linkMarker)) {
        throw new Error(`${page.rel}: missing static switcher marker ${linkMarker}`);
      }
    }
    if (!html.includes("data-theme-toggle") || !html.includes(" hidden")) {
      throw new Error(`${page.rel}: theme toggle must stay hidden without JavaScript`);
    }
    if (!html.includes("data-lightbox") || !html.includes(".png")) {
      throw new Error(`${page.rel}: lightbox thumbnails must link directly to PNG files without JS`);
    }
    if (!html.includes("localStorage.setItem") || !html.includes("kestic-lang")) {
      throw new Error(`${page.rel}: missing kestic-lang switcher persistence script`);
    }
    const htmlCloseIdx = html.toLowerCase().lastIndexOf("</html>");
    if (htmlCloseIdx === -1 || html.slice(htmlCloseIdx).includes("<script")) {
      throw new Error(`${page.rel}: inline script emitted outside </html>`);
    }

    // AC-M9-217-4 (a): showcase -> handbook cross-link in same active locale
    if (!html.includes(page.expectedHandbookHref)) {
      throw new Error(`${page.rel}: missing localized handbook link ${page.expectedHandbookHref}`);
    }
  }

  // AC-M9-217-1 (b): de-ch showcase prose and UI attributes have no ß, „/“, or spaced %
  const deChShowcase = readRequiredHtml(outDir, "de-ch/index.html");
  assertSwissOrthography(extractVisibleProse(deChShowcase), "de-ch/index.html prose");
  assertSwissOrthography(extractUiTextAttributes(deChShowcase).join("\n"), "de-ch/index.html attributes");

  // AC-M9-217-4 (a): every handbook page in en, de, de-ch links back to its locale showcase root
  const docsChecks: readonly { readonly dir: string; readonly expectedHomeHref: string }[] = [
    { dir: "docs", expectedHomeHref: 'href="/kestic/"' },
    { dir: "de/docs", expectedHomeHref: 'href="/kestic/de/"' },
    { dir: "de-ch/docs", expectedHomeHref: 'href="/kestic/de-ch/"' },
  ];
  for (const check of docsChecks) {
    const dirPath = path.join(outDir, check.dir);
    const files = collectHtmlFiles(dirPath, outDir);
    if (files.length === 0) {
      throw new Error(`Missing built handbook HTML files under ${check.dir}/`);
    }
    for (const rel of files) {
      const html = readRequiredHtml(outDir, rel);
      if (!html.includes(check.expectedHomeHref)) {
        throw new Error(`${rel}: missing cross-link back to ${check.expectedHomeHref}`);
      }
    }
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

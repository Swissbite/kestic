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
import { findTagClose, scanHtml } from "../i18n/html-scan.ts";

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

const UI_TEXT_ATTRS = new Set([
  "aria-label",
  "title",
  "alt",
  "data-caption",
  "data-theme-prefix",
  "data-label-auto",
  "data-label-light",
  "data-label-dark",
  "data-action-auto",
  "data-action-light",
  "data-action-dark",
]);

function extractVisibleProse(html: string): string {
  let prose = "";
  scanHtml(html, {
    rawInlineTags: new Set(["code", "pre"]),
    onText: (chunk, inRawInline) => {
      if (!inRawInline) {
        prose += chunk;
      }
    },
  });
  return prose;
}

function extractUiTextAttributes(html: string): string[] {
  const out: string[] = [];
  const attrRe = /([a-zA-Z_:][\w:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')/g;
  scanHtml(html, {
    onTag: (rawTag, _tagName, isClosing) => {
      if (isClosing) {
        return;
      }
      for (const m of rawTag.matchAll(attrRe)) {
        const name = m[1]?.toLowerCase() ?? "";
        if (UI_TEXT_ATTRS.has(name)) {
          out.push(m[2] ?? m[3] ?? "");
        }
      }
    },
  });
  return out;
}

function extractScriptBlocks(html: string): string[] {
  const scripts: string[] = [];
  scanHtml(html, {
    onRawElement: (rawBlock, tagName) => {
      if (tagName === "script") {
        scripts.push(rawBlock);
      }
    },
  });
  return scripts;
}

function getHtmlAttributes(rawTag: string): Array<{ readonly name: string; readonly value: string }> {
  const wsIdx = rawTag.search(/\s/);
  if (wsIdx === -1) {
    return [];
  }
  const endIdx = rawTag.endsWith("/>") ? rawTag.length - 2 : rawTag.length - 1;
  const attrSlice = rawTag.slice(wsIdx, endIdx);
  const attrRe = /([a-zA-Z_:][\w:.-]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
  const attrs: Array<{ readonly name: string; readonly value: string }> = [];
  for (const match of attrSlice.matchAll(attrRe)) {
    attrs.push({
      name: (match[1] ?? "").toLowerCase(),
      value: match[2] ?? match[3] ?? match[4] ?? "",
    });
  }
  return attrs;
}

function getHtmlAttributeValue(rawTag: string, attrName: string): string | null {
  for (const attr of getHtmlAttributes(rawTag)) {
    if (attr.name === attrName) {
      return attr.value;
    }
  }
  return null;
}

function hasHtmlAttribute(rawTag: string, attrName: string): boolean {
  return getHtmlAttributeValue(rawTag, attrName) !== null;
}

function extractAstroCidAttrs(rawTag: string): Set<string> {
  const cids = new Set<string>();
  for (const attr of getHtmlAttributes(rawTag)) {
    if (attr.name.startsWith("data-astro-cid-")) {
      cids.add(attr.name);
    }
  }
  return cids;
}

function extractRawElementBody(rawBlock: string, tagName: string): string {
  const closeGt = findTagClose(rawBlock, 1);
  if (closeGt === -1) {
    return "";
  }
  const lower = rawBlock.toLowerCase();
  const closeIdx = lower.lastIndexOf(`</${tagName}`);
  return closeIdx === -1 ? rawBlock.slice(closeGt + 1) : rawBlock.slice(closeGt + 1, closeIdx);
}

function stripJsComments(src: string): string {
  let out = "";
  let quote = "";
  let i = 0;
  while (i < src.length) {
    const ch = src[i] ?? "";
    const next = src[i + 1] ?? "";
    if (quote !== "") {
      out += ch;
      if (ch === "\\" && i + 1 < src.length) {
        out += next;
        i += 2;
        continue;
      }
      if (ch === quote) {
        quote = "";
      }
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === "/" && next === "/") {
      const nl = src.indexOf("\n", i + 2);
      if (nl === -1) {
        break;
      }
      out += "\n";
      i = nl + 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      const end = src.indexOf("*/", i + 2);
      if (end === -1) {
        break;
      }
      out += " ";
      i = end + 2;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

function stripCssComments(css: string): string {
  let out = "";
  let quote = "";
  let i = 0;
  while (i < css.length) {
    const ch = css[i] ?? "";
    const next = css[i + 1] ?? "";
    if (quote !== "") {
      out += ch;
      if (ch === "\\" && i + 1 < css.length) {
        out += next;
        i += 2;
        continue;
      }
      if (ch === quote) {
        quote = "";
      }
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      const end = css.indexOf("*/", i + 2);
      if (end === -1) {
        break;
      }
      out += " ";
      i = end + 2;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

function findMatchingBrace(css: string, openBraceIdx: number): number {
  let depth = 1;
  let quote = "";
  for (let i = openBraceIdx + 1; i < css.length; i += 1) {
    const ch = css[i] ?? "";
    if (quote !== "") {
      if (ch === "\\" && i + 1 < css.length) {
        i += 1;
        continue;
      }
      if (ch === quote) {
        quote = "";
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "{") {
      depth += 1;
    } else if (ch === "}") {
      depth -= 1;
      if (depth === 0) {
        return i;
      }
    }
  }
  return -1;
}

function isValidReducedMotionNoPreferencePrelude(prelude: string): boolean {
  return /^(?:(?:all|screen)\s+and\s+)?\(\s*prefers-reduced-motion\s*:\s*no-preference\s*\)$/i.test(
    prelude.trim(),
  );
}

function hasReducedMotionViewTransition(css: string): boolean {
  const stripped = stripCssComments(css);
  const mediaStartRe = /@media\b([^{]*)\{/gi;
  let hasGuardedTransition = false;
  let outsideValidMedia = "";
  let cursor = 0;

  for (const match of stripped.matchAll(mediaStartRe)) {
    const start = match.index ?? 0;
    if (start < cursor) {
      continue;
    }
    const openBraceIdx = start + match[0].length - 1;
    const closeBraceIdx = findMatchingBrace(stripped, openBraceIdx);
    if (closeBraceIdx === -1) {
      continue;
    }
    if (isValidReducedMotionNoPreferencePrelude(match[1] ?? "")) {
      outsideValidMedia += stripped.slice(cursor, start);
      const body = stripped.slice(openBraceIdx + 1, closeBraceIdx);
      if (/@view-transition\s*\{[^}]*\bnavigation\s*:\s*auto\b[^}]*\}/i.test(body)) {
        hasGuardedTransition = true;
      }
      cursor = closeBraceIdx + 1;
    }
  }
  outsideValidMedia += stripped.slice(cursor);

  return hasGuardedTransition && !/@view-transition\b/i.test(outsideValidMedia);
}

function collectCssStyleRules(
  css: string,
  out: Array<{ readonly selector: string; readonly body: string }>,
): void {
  let stmtStart = 0;
  let i = 0;
  let quote = "";
  while (i < css.length) {
    const ch = css[i] ?? "";
    if (quote !== "") {
      if (ch === "\\" && i + 1 < css.length) {
        i += 2;
        continue;
      }
      if (ch === quote) {
        quote = "";
      }
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      i += 1;
      continue;
    }
    if (ch === ";") {
      stmtStart = i + 1;
      i += 1;
      continue;
    }
    if (ch === "{") {
      const header = css.slice(stmtStart, i).trim();
      const closeIdx = findMatchingBrace(css, i);
      if (closeIdx === -1) {
        break;
      }
      const body = css.slice(i + 1, closeIdx);
      if (header.startsWith("@")) {
        if (/^@(?:media|supports|layer|document|scope|container)\b/i.test(header)) {
          collectCssStyleRules(body, out);
        }
      } else {
        out.push({ selector: header, body });
      }
      stmtStart = closeIdx + 1;
      i = closeIdx + 1;
      continue;
    }
    i += 1;
  }
}

function hasUnscopedThemeToggleHideRule(
  css: string,
  buttonAstroCids: ReadonlySet<string>,
): boolean {
  const rules: Array<{ readonly selector: string; readonly body: string }> = [];
  collectCssStyleRules(stripCssComments(css), rules);
  for (const rule of rules) {
    if (!/\bdisplay\s*:\s*none\b/i.test(rule.body)) {
      continue;
    }
    for (const part of rule.selector.split(",")) {
      const match = /^html:not\(\.js\)\s+\.theme-toggle((?:\[data-astro-cid-[a-z0-9-]+\])*)$/i.exec(
        part.trim(),
      );
      if (match === null) {
        continue;
      }
      const cidQualifiers = match[1] ?? "";
      const requiredCids = [...cidQualifiers.matchAll(/\[(data-astro-cid-[a-z0-9-]+)\]/gi)].map(
        (m) => (m[1] ?? "").toLowerCase(),
      );
      if (requiredCids.every((cid) => buttonAstroCids.has(cid))) {
        return true;
      }
    }
  }
  return false;
}

export function verifyThemeToggleAndViewTransition(html: string, where: string): void {
  let inHead = false;
  let hasPrePaintJsMarker = false;
  let foundToggle = false;
  let toggleHasThemeToggleClass = false;
  let toggleHasHiddenAttr = false;
  const buttonAstroCids = new Set<string>();
  let allStyles = "";

  scanHtml(html, {
    onTag: (rawTag, tagName, isClosing) => {
      if (tagName === "head") {
        inHead = !isClosing;
      } else if (tagName === "body" && !isClosing) {
        inHead = false;
      }
      if (!isClosing && tagName === "button" && hasHtmlAttribute(rawTag, "data-theme-toggle")) {
        foundToggle = true;
        const classes = (getHtmlAttributeValue(rawTag, "class") ?? "")
          .split(/\s+/)
          .filter(Boolean);
        if (classes.includes("theme-toggle")) {
          toggleHasThemeToggleClass = true;
        }
        if (hasHtmlAttribute(rawTag, "hidden")) {
          toggleHasHiddenAttr = true;
        }
        for (const cid of extractAstroCidAttrs(rawTag)) {
          buttonAstroCids.add(cid);
        }
      }
    },
    onRawElement: (rawBlock, tagName) => {
      if (tagName === "script" && inHead) {
        const closeGt = findTagClose(rawBlock, 1);
        const openTag = closeGt === -1 ? rawBlock : rawBlock.slice(0, closeGt + 1);
        const scriptType = (getHtmlAttributeValue(openTag, "type") ?? "").trim().toLowerCase();
        const isClassicScript =
          scriptType === "" ||
          scriptType === "text/javascript" ||
          scriptType === "application/javascript";
        const jsBody = stripJsComments(extractRawElementBody(rawBlock, "script"));
        if (
          !hasHtmlAttribute(openTag, "src") &&
          !hasHtmlAttribute(openTag, "nomodule") &&
          isClassicScript &&
          /document\.documentElement\.classList\.add\(\s*["']js["']\s*\)/.test(jsBody)
        ) {
          hasPrePaintJsMarker = true;
        }
      } else if (tagName === "style") {
        allStyles += `${extractRawElementBody(rawBlock, "style")}\n`;
      }
    },
  });

  if (!hasPrePaintJsMarker) {
    throw new Error(`${where}: missing pre-paint classList.add("js") inline script in <head>`);
  }
  if (!foundToggle) {
    throw new Error(`${where}: missing [data-theme-toggle] button`);
  }
  if (!toggleHasThemeToggleClass) {
    throw new Error(`${where}: [data-theme-toggle] must carry the theme-toggle class`);
  }
  if (toggleHasHiddenAttr) {
    throw new Error(`${where}: [data-theme-toggle] must not carry the hidden attribute`);
  }
  if (!hasUnscopedThemeToggleHideRule(allStyles, buttonAstroCids)) {
    throw new Error(`${where}: missing unscoped html:not(.js) .theme-toggle { display: none } CSS rule`);
  }
  if (!hasReducedMotionViewTransition(allStyles)) {
    throw new Error(`${where}: missing @view-transition { navigation: auto } inside prefers-reduced-motion: no-preference`);
  }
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
    const scripts = extractScriptBlocks(html);
    const hasRedirectScript = scripts.some(
      (s) => s.includes("location.replace(") && s.includes("kestic-lang"),
    );
    const hasAnyRedirect = scripts.some((s) => s.includes("location.replace("));
    if (page.expectRedirectScript && !hasRedirectScript) {
      throw new Error(`${page.rel}: missing root browser-language redirect script`);
    }
    if (!page.expectRedirectScript && hasAnyRedirect) {
      throw new Error(`${page.rel}: localized showcase page must not contain root redirect script`);
    }

    // AC-M9-217-3 (b) & AC-M9-217-4 (b): works without JS (real static links, hidden toggle, png href)
    for (const linkMarker of expectedStaticSwitcherLinks) {
      if (!html.includes(linkMarker)) {
        throw new Error(`${page.rel}: missing static switcher marker ${linkMarker}`);
      }
    }
    verifyThemeToggleAndViewTransition(html, page.rel);
    if (!html.includes("data-lightbox") || !html.includes(".png")) {
      throw new Error(`${page.rel}: lightbox thumbnails must link directly to PNG files without JS`);
    }
    if (!scripts.some((s) => s.includes("localStorage.setItem") && s.includes("kestic-lang"))) {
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
      if (check.dir === "de-ch/docs") {
        assertSwissOrthography(extractVisibleProse(html), `${rel} prose`);
        assertSwissOrthography(extractUiTextAttributes(html).join("\n"), `${rel} attributes`);
        const articleStart = html.indexOf("<article");
        const articleEnd = articleStart === -1 ? -1 : html.indexOf("</article>", articleStart);
        if (articleStart === -1 || articleEnd === -1) {
          throw new Error(`${rel}: missing <article> container`);
        }
        const articleBodyStart = html.indexOf(">", articleStart);
        const articleHtml =
          articleBodyStart === -1 ? "" : html.slice(articleBodyStart + 1, articleEnd);
        if (articleHtml.trim() === "") {
          throw new Error(`${rel}: empty <article> body`);
        }
        if (
          articleHtml.includes('href="/kestic/de/docs/') ||
          articleHtml.includes("href='/kestic/de/docs/")
        ) {
          throw new Error(`${rel}: article still links to /kestic/de/docs/ instead of /de-ch/docs/`);
        }
      }
      verifyThemeToggleAndViewTransition(html, rel);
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

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Derives Swiss German (`de-ch`) handbook prose and rendered HTML from standard German (`de`)
// using the same orthography rules as `scripts/po-generate-variants.sh` (`ß` -> `ss`,
// `„…“` -> `«…»`, and spaced percentages `25 %` -> `25%`) while preserving HTML attributes,
// inline `<code>`, `<pre>`, `<script>`, and `<style>` blocks and rewriting `/de/docs/` links.

import { scanHtml } from "./html-scan.ts";

export type SiteLocale = "en" | "de" | "de-ch";

export function toSwissGermanText(text: string): string {
  return text
    .replaceAll("ß", "ss")
    .replaceAll("„", "«")
    .replaceAll("“", "»")
    .replace(/(\d)(?:[\u00a0\u202f\s]|&nbsp;|&#0*160;|&#x0*a0;)+%/gi, "$1%");
}

export function transformSwissGermanStrings<T>(value: T): T {
  if (typeof value === "string") {
    return toSwissGermanText(value) as T;
  }
  if (Array.isArray(value)) {
    return value.map((item) => transformSwissGermanStrings(item)) as T;
  }
  if (value !== null && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(value)) {
      out[key] = transformSwissGermanStrings(entry);
    }
    return out as T;
  }
  return value;
}

function rewriteAnchorTagHref(tag: string, cleanBase: string): string {
  const deDocsRoot = `${cleanBase}/de/docs`;
  const chDocsRoot = `${cleanBase}/de-ch/docs`;
  const len = tag.length;
  let i = 0;

  // Copy `<a` (tag prefix up to whitespace, `/`, or `>`).
  while (i < len && !/[\s/>]/.test(tag[i] ?? "")) {
    i += 1;
  }
  let out = tag.slice(0, i);

  while (i < len) {
    const wsStart = i;
    while (i < len && /[\s/]/.test(tag[i] ?? "")) {
      i += 1;
    }
    out += tag.slice(wsStart, i);
    if (i >= len || tag[i] === ">") {
      out += tag.slice(i);
      break;
    }

    const nameStart = i;
    while (i < len && !/[\s=/>]/.test(tag[i] ?? "")) {
      i += 1;
    }
    const attrName = tag.slice(nameStart, i);
    out += attrName;

    const eqWsStart = i;
    while (i < len && /\s/.test(tag[i] ?? "")) {
      i += 1;
    }
    if (tag[i] !== "=") {
      out += tag.slice(eqWsStart, i);
      continue;
    }
    i += 1;
    while (i < len && /\s/.test(tag[i] ?? "")) {
      i += 1;
    }
    out += tag.slice(eqWsStart, i);

    if (i >= len || tag[i] === ">") {
      continue;
    }

    const quote = tag[i] === '"' || tag[i] === "'" ? (tag[i] ?? "") : "";
    let rawVal = "";
    let consumedEnd = i;
    if (quote !== "") {
      const valStart = i + 1;
      const closeIdx = tag.indexOf(quote, valStart);
      if (closeIdx === -1) {
        out += tag.slice(i);
        break;
      }
      rawVal = tag.slice(valStart, closeIdx);
      consumedEnd = closeIdx + 1;
    } else {
      const valStart = i;
      while (i < len && !/[\s>]/.test(tag[i] ?? "")) {
        i += 1;
      }
      rawVal = tag.slice(valStart, i);
      consumedEnd = i;
    }

    const nextCh = rawVal[deDocsRoot.length];
    const isDeDocsHref =
      rawVal === deDocsRoot ||
      (rawVal.startsWith(deDocsRoot) &&
        (nextCh === "/" || nextCh === "#" || nextCh === "?"));
    if (attrName.toLowerCase() === "href" && isDeDocsHref) {
      const rewritten = `${chDocsRoot}${rawVal.slice(deDocsRoot.length)}`;
      out += `${quote}${rewritten}${quote}`;
    } else {
      out += tag.slice(i - (quote !== "" ? 0 : rawVal.length), consumedEnd);
    }
    i = consumedEnd;
  }

  return out;
}

const PRESERVED_INLINE_RAW_TAGS = new Set(["code", "pre"]);

export function toSwissGermanDocsHtml(html: string, base: string): string {
  const cleanBase = base.replace(/\/$/, "");
  let out = "";

  scanHtml(html, {
    rawInlineTags: PRESERVED_INLINE_RAW_TAGS,
    onText: (chunk, inRawInline) => {
      out += inRawInline ? chunk : toSwissGermanText(chunk);
    },
    onComment: (raw) => {
      out += raw;
    },
    onDeclaration: (raw) => {
      out += raw;
    },
    onRawElement: (raw) => {
      out += raw;
    },
    onTag: (rawTag, tagName, isClosing, inRawInline) => {
      if (!inRawInline && !isClosing && tagName === "a") {
        out += rewriteAnchorTagHref(rawTag, cleanBase);
      } else {
        out += rawTag;
      }
    },
  });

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

export function extractVisibleProse(html: string): string {
  let prose = "";
  scanHtml(html, {
    rawInlineTags: PRESERVED_INLINE_RAW_TAGS,
    onText: (chunk, inRawInline) => {
      if (!inRawInline) {
        prose += chunk;
      }
    },
  });
  return prose;
}

export function extractUiTextAttributes(html: string): string[] {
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

export function assertSwissOrthography(text: string, where: string): void {
  if (text.includes("ß") || text.includes("„") || text.includes("“")) {
    throw new Error(`${where}: Swiss German text still contains ß or „/“`);
  }
  if (/\d(?:[\u00a0\u202f\s]|&nbsp;|&#0*160;|&#x0*a0;)+%/i.test(text)) {
    throw new Error(`${where}: Swiss German text still contains spaced percentage`);
  }
}

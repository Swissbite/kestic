// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Derives Swiss German (`de-ch`) handbook prose and rendered HTML from standard German (`de`)
// using the same orthography rules as `scripts/po-generate-variants.sh` (`ß` -> `ss`,
// `„…“` -> `«…»`, and spaced percentages `25 %` -> `25%`) while preserving HTML attributes,
// inline `<code>`, `<pre>`, `<script>`, and `<style>` blocks and rewriting `/de/docs/` links.

export type SiteLocale = "en" | "de" | "de-ch";
export type OfflineDocsLocale = "en" | "de";

export function toSwissGermanText(text: string): string {
  return text
    .replaceAll("ß", "ss")
    .replaceAll("„", "«")
    .replaceAll("“", "»")
    .replace(/(\d)[\u00a0 ]%/g, "$1%");
}

function findTagClose(html: string, from: number): number {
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

function rewriteAnchorTagHref(tag: string, cleanBase: string): string {
  const dePrefix = `${cleanBase}/de/docs/`;
  const chPrefix = `${cleanBase}/de-ch/docs/`;
  return tag.replace(
    /(^|\s)(href\s*=\s*)(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/gi,
    (
      full,
      lead: string,
      attrPrefix: string,
      doubleVal?: string,
      singleVal?: string,
      unquotedVal?: string,
    ) => {
      const val = doubleVal ?? singleVal ?? unquotedVal;
      if (val === undefined || !val.startsWith(dePrefix)) {
        return full;
      }
      const quote = doubleVal !== undefined ? '"' : singleVal !== undefined ? "'" : "";
      const rewritten = `${chPrefix}${val.slice(dePrefix.length)}`;
      return `${lead}${attrPrefix}${quote}${rewritten}${quote}`;
    },
  );
}

const PRESERVED_INLINE_RAW_TAGS = new Set(["code", "pre"]);
const INLINE_RAW_MARKER_RE = /^<(\/?)(code|pre)(?=[\s/>]|$)/i;

function isTagNameBoundary(ch: string | undefined): boolean {
  return ch === undefined || ch === ">" || ch === "/" || /\s/.test(ch);
}

function findRawClosingTagEnd(
  html: string,
  lowerHtml: string,
  from: number,
  tagName: string,
): number {
  const needle = `</${tagName}`;
  let idx = lowerHtml.indexOf(needle, from);
  while (idx !== -1) {
    if (isTagNameBoundary(html[idx + needle.length])) {
      const closeGt = findTagClose(html, idx + needle.length);
      return closeGt === -1 ? html.length : closeGt + 1;
    }
    idx = lowerHtml.indexOf(needle, idx + 2);
  }
  return html.length;
}

export function toSwissGermanDocsHtml(html: string, base: string): string {
  const cleanBase = base.replace(/\/$/, "");
  const lowerHtml = html.replace(/[A-Z]/g, (ch) => ch.toLowerCase());
  const rawStack: string[] = [];
  let out = "";
  let cursor = 0;

  while (cursor < html.length) {
    const lt = html.indexOf("<", cursor);
    if (lt === -1) {
      const tail = html.slice(cursor);
      out += rawStack.length === 0 ? toSwissGermanText(tail) : tail;
      break;
    }

    if (lt > cursor) {
      const textChunk = html.slice(cursor, lt);
      out += rawStack.length === 0 ? toSwissGermanText(textChunk) : textChunk;
    }

    if (rawStack.length > 0) {
      // Inside <code>/<pre>, `<` may be literal text (e.g. `a < b`); only process nested code/pre tags.
      const marker = INLINE_RAW_MARKER_RE.exec(html.slice(lt, lt + 16));
      if (marker !== null) {
        const closeGt = findTagClose(html, lt + 1);
        if (closeGt !== -1) {
          const rawTag = html.slice(lt, closeGt + 1);
          const isClosing = marker[1] === "/";
          const tagName = (marker[2] ?? "").toLowerCase();
          const isSelfClosing = !isClosing && /\/\s*>$/.test(rawTag);
          if (isClosing) {
            const idx = rawStack.lastIndexOf(tagName);
            if (idx !== -1) {
              rawStack.splice(idx, 1);
            }
          } else if (!isSelfClosing) {
            rawStack.push(tagName);
          }
          out += rawTag;
          cursor = closeGt + 1;
          continue;
        }
      }
      out += "<";
      cursor = lt + 1;
      continue;
    }

    if (html.startsWith("<!--", lt)) {
      const commentEnd = html.indexOf("-->", lt + 4);
      const end = commentEnd === -1 ? html.length : commentEnd + 3;
      out += html.slice(lt, end);
      cursor = end;
      continue;
    }

    const closeGt = findTagClose(html, lt + 1);
    if (closeGt === -1) {
      out += html.slice(lt);
      break;
    }

    const rawTag = html.slice(lt, closeGt + 1);
    const tagMatch = /^<(\/)?([A-Za-z][A-Za-z0-9:-]*)(?=[\s/>]|$)/.exec(rawTag);
    if (tagMatch !== null) {
      const isClosing = tagMatch[1] === "/";
      const tagName = (tagMatch[2] ?? "").toLowerCase();
      const isSelfClosing = !isClosing && /\/\s*>$/.test(rawTag);
      if (!isClosing && !isSelfClosing && (tagName === "script" || tagName === "style")) {
        const end = findRawClosingTagEnd(html, lowerHtml, closeGt + 1, tagName);
        out += html.slice(lt, end);
        cursor = end;
        continue;
      }
      if (PRESERVED_INLINE_RAW_TAGS.has(tagName) && !isClosing && !isSelfClosing) {
        rawStack.push(tagName);
      }
      if (!isClosing && tagName === "a") {
        out += rewriteAnchorTagHref(rawTag, cleanBase);
        cursor = closeGt + 1;
        continue;
      }
    }

    out += rawTag;
    cursor = closeGt + 1;
  }

  return out;
}

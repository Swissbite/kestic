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
    .replace(/(\d)(?:[\u00a0 ]|&nbsp;)%/g, "$1%");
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
  const len = tag.length;
  let i = 0;

  // Copy `<a` (tag prefix up to first whitespace or `>`).
  while (i < len && !/\s/.test(tag[i] ?? "") && tag[i] !== ">") {
    i += 1;
  }
  let out = tag.slice(0, i);

  while (i < len) {
    const wsStart = i;
    while (i < len && /\s/.test(tag[i] ?? "")) {
      i += 1;
    }
    out += tag.slice(wsStart, i);
    if (i >= len || tag[i] === ">" || tag[i] === "/") {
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

    if (attrName.toLowerCase() === "href" && rawVal.startsWith(dePrefix)) {
      const rewritten = `${chPrefix}${rawVal.slice(dePrefix.length)}`;
      out += `${quote}${rewritten}${quote}`;
    } else {
      out += tag.slice(i - (quote !== "" ? 0 : rawVal.length), consumedEnd);
    }
    i = consumedEnd;
  }

  return out;
}

const PRESERVED_INLINE_RAW_TAGS = new Set(["code", "pre"]);
const INLINE_RAW_MARKER_RE = /^<(\/?)(code|pre)(?=[\s/>]|$)/i;
const TAG_START_RE = /<(\/)?([A-Za-z][A-Za-z0-9:-]*)(?=[\s/>]|$)/y;
const DECL_START_RE = /<![A-Za-z]/y;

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
      let end: number;
      if (html.startsWith("<!-->", lt)) {
        end = lt + 5;
      } else if (html.startsWith("<!--->", lt)) {
        end = lt + 6;
      } else {
        const commentEnd = html.indexOf("-->", lt + 4);
        end = commentEnd === -1 ? html.length : commentEnd + 3;
      }
      out += html.slice(lt, end);
      cursor = end;
      continue;
    }

    DECL_START_RE.lastIndex = lt;
    if (DECL_START_RE.test(html)) {
      const closeGt = findTagClose(html, lt + 2);
      if (closeGt === -1) {
        out += html.slice(lt);
        break;
      }
      out += html.slice(lt, closeGt + 1);
      cursor = closeGt + 1;
      continue;
    }

    TAG_START_RE.lastIndex = lt;
    const tagMatch = TAG_START_RE.exec(html);
    if (tagMatch === null) {
      out += "<";
      cursor = lt + 1;
      continue;
    }

    const closeGt = findTagClose(html, lt + 1);
    if (closeGt === -1) {
      out += html.slice(lt);
      break;
    }

    const rawTag = html.slice(lt, closeGt + 1);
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

    out += rawTag;
    cursor = closeGt + 1;
  }

  return out;
}

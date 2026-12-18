// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Shared HTML5-aware scanner for post-processing and verifying built Astro HTML
// (comments, declarations, non-void `<script>`/`<style>` raw-text blocks, and tag attributes).

const TAG_START_RE = /<(\/)?([A-Za-z][A-Za-z0-9:-]*)(?=[\s/>]|$)/y;
const DECL_START_RE = /<![A-Za-z]/y;

export function findTagClose(html: string, from: number): number {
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

export function isTagNameBoundary(ch: string | undefined): boolean {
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

export interface HtmlScanHandlers {
  readonly rawInlineTags?: ReadonlySet<string>;
  onText?(chunk: string, inRawInline: boolean): void;
  onComment?(rawComment: string): void;
  onDeclaration?(rawDecl: string): void;
  onRawElement?(rawBlock: string, tagName: string): void;
  onTag?(
    rawTag: string,
    tagName: string,
    isClosing: boolean,
    inRawInline: boolean,
  ): void;
}

export function scanHtml(html: string, handlers: HtmlScanHandlers): void {
  // Lowercase ASCII only so UTF-16 offsets stay 1:1 with `html`.
  const lowerHtml = html.replace(/[A-Z]/g, (ch) => ch.toLowerCase());
  const rawInlineTags = handlers.rawInlineTags ?? new Set<string>();
  const rawStack: string[] = [];
  let cursor = 0;

  while (cursor < html.length) {
    const lt = html.indexOf("<", cursor);
    if (lt === -1) {
      handlers.onText?.(html.slice(cursor), rawStack.length > 0);
      break;
    }

    if (lt > cursor) {
      handlers.onText?.(html.slice(cursor, lt), rawStack.length > 0);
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
      handlers.onComment?.(html.slice(lt, end));
      cursor = end;
      continue;
    }

    DECL_START_RE.lastIndex = lt;
    if (DECL_START_RE.test(html)) {
      const closeGt = findTagClose(html, lt + 2);
      if (closeGt === -1) {
        handlers.onDeclaration?.(html.slice(lt));
        break;
      }
      handlers.onDeclaration?.(html.slice(lt, closeGt + 1));
      cursor = closeGt + 1;
      continue;
    }

    TAG_START_RE.lastIndex = lt;
    const tagMatch = TAG_START_RE.exec(html);
    if (tagMatch === null) {
      handlers.onText?.("<", rawStack.length > 0);
      cursor = lt + 1;
      continue;
    }

    const closeGt = findTagClose(html, lt + 1);
    if (closeGt === -1) {
      handlers.onText?.(html.slice(lt), rawStack.length > 0);
      break;
    }

    const rawTag = html.slice(lt, closeGt + 1);
    const isClosing = tagMatch[1] === "/";
    const tagName = (tagMatch[2] ?? "").toLowerCase();

    // Non-void HTML5 raw-text elements (`<script>`, `<style>`) never self-close with `/>`.
    if (!isClosing && (tagName === "script" || tagName === "style")) {
      const end = findRawClosingTagEnd(html, lowerHtml, closeGt + 1, tagName);
      handlers.onRawElement?.(html.slice(lt, end), tagName);
      cursor = end;
      continue;
    }

    if (rawInlineTags.has(tagName)) {
      if (isClosing) {
        const idx = rawStack.lastIndexOf(tagName);
        if (idx !== -1) {
          rawStack.splice(idx, 1);
        }
      } else {
        rawStack.push(tagName);
      }
      handlers.onTag?.(rawTag, tagName, isClosing, true);
      cursor = closeGt + 1;
      continue;
    }

    handlers.onTag?.(rawTag, tagName, isClosing, rawStack.length > 0);
    cursor = closeGt + 1;
  }
}

export function stripScriptsAndStyles(html: string): string {
  let out = "";
  scanHtml(html, {
    onText: (chunk) => {
      out += chunk;
    },
    onComment: (raw) => {
      out += raw;
    },
    onDeclaration: (raw) => {
      out += raw;
    },
    onTag: (rawTag) => {
      out += rawTag;
    },
  });
  return out;
}

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Pure Markdown heading and HTML anchor extraction shared by Astro handbook pages
// (`site/src/pages/docs/[...slug].astro`) and the build-time link checker
// (`site/src/integrations/docs-links.ts`). Matches `github-slugger@2.0.0`
// without any Node.js or DOM dependencies.

export interface DocHeading {
  readonly id: string;
  readonly text: string;
}

export interface DocOutline {
  readonly anchors: Set<string>;
  readonly h2Headings: DocHeading[];
}

const BLOCK_HTML_START_RE =
  /^[ ]{0,3}<(?:\/?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|nav|noframes|ol|optgroup|option|p|param|pre|script|search|section|style|summary|table|tbody|td|tfoot|th|thead|title|tr|track|textarea|ul)(?:[\s/>]|$)|!)/i;

const ATX_HEADING_RE = /^[ ]{0,3}#{1,6}(?:[ \t]|$)/;
const LIST_ITEM_RE = /^[ ]{0,3}(?:[-*+](?:[ \t]|$)|\d+[.)](?:[ \t]|$))/;
const BLOCKQUOTE_RE = /^[ ]{0,3}>/;
const BLANK_BLOCKQUOTE_RE = /^[ ]{0,3}>[ \t]*$/;
const LIST_OR_QUOTE_RE = /^[ ]{0,3}(?:>|[-*+](?:[ \t]|$)|\d+[.)](?:[ \t]|$))/;
const SETEXT_UNDERLINE_RE = /^[ ]{0,3}(?:=+|-+)[ \t]*$/;

function matchFenceOpener(line: string): { readonly ch: string; readonly len: number } | null {
  const openFence = /^[ ]{0,3}(`{3,}|~{3,})(.*)$/.exec(line);
  if (openFence?.[1] === undefined) {
    return null;
  }
  const marker = openFence[1];
  const info = openFence[2] ?? "";
  if (marker[0] === "`" && info.includes("`")) {
    return null;
  }
  return { ch: marker[0] ?? "", len: marker.length };
}

export function slugifyHeading(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N} _-]/gu, "")
    .replace(/ /g, "-");
}

function decodeHtmlEntities(text: string): string {
  return text
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&apos;", "'")
    .replaceAll("&nbsp;", "\u00a0")
    .replace(/&#0*160;/g, "\u00a0")
    .replace(/&#x0*a0;/gi, "\u00a0")
    .replaceAll("&amp;", "&");
}

function findTagEnd(s: string, from: number): number {
  let quote = "";
  for (let i = from; i < s.length; i += 1) {
    const ch = s[i] ?? "";
    if (quote !== "") {
      if (ch === quote) {
        quote = "";
      }
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "<") {
      return -1;
    } else if (ch === ">") {
      return i;
    }
  }
  return -1;
}

function isThematicBreak(line: string): boolean {
  let i = 0;
  while (i < 3 && line[i] === " ") {
    i += 1;
  }
  const marker = line[i];
  if (marker !== "-" && marker !== "*" && marker !== "_") {
    return false;
  }
  let count = 0;
  for (; i < line.length; i += 1) {
    const ch = line[i];
    if (ch === marker) {
      count += 1;
    } else if (ch !== " " && ch !== "\t") {
      return false;
    }
  }
  return count >= 3;
}

function findExactBackticks(text: string, from: number, count: number): number {
  const ticks = "`".repeat(count);
  let idx = text.indexOf(ticks, from);
  while (idx !== -1 && (text[idx - 1] === "`" || text[idx + count] === "`")) {
    idx = text.indexOf(ticks, idx + 1);
  }
  return idx;
}

function stripCommentsOnLine(
  line: string,
  inComment: boolean,
  openTicks: number,
  paraRest: string,
): { readonly text: string; readonly inComment: boolean; readonly openTicks: number } {
  let out = "";
  let i = 0;
  let comment = inComment;
  let ticksOpen = openTicks;

  while (i < line.length) {
    if (comment) {
      const end = line.indexOf("-->", i);
      if (end === -1) {
        return { text: out, inComment: true, openTicks: 0 };
      }
      comment = false;
      i = end + 3;
      continue;
    }

    if (ticksOpen > 0) {
      const closeIdx = findExactBackticks(line, i, ticksOpen);
      if (closeIdx === -1) {
        out += line.slice(i);
        return { text: out, inComment: false, openTicks: ticksOpen };
      }
      const spanEnd = closeIdx + ticksOpen;
      out += line.slice(i, spanEnd);
      ticksOpen = 0;
      i = spanEnd;
      continue;
    }

    if (line[i] === "\\" && i + 1 < line.length) {
      out += line.slice(i, i + 2);
      i += 2;
      continue;
    }

    if (line[i] === "`") {
      let tickEnd = i;
      while (tickEnd < line.length && line[tickEnd] === "`") {
        tickEnd += 1;
      }
      const tickCount = tickEnd - i;
      const closeIdx = findExactBackticks(line, tickEnd, tickCount);
      if (closeIdx !== -1) {
        const spanEnd = closeIdx + tickCount;
        out += line.slice(i, spanEnd);
        i = spanEnd;
        continue;
      }
      if (paraRest !== "" && findExactBackticks(paraRest, 0, tickCount) !== -1) {
        out += line.slice(i);
        return { text: out, inComment: false, openTicks: tickCount };
      }
      out += line.slice(i, tickEnd);
      i = tickEnd;
      continue;
    }

    if (
      line[i] === "<" &&
      !line.startsWith("<!--", i) &&
      /^<(\/?)([A-Za-z][A-Za-z0-9:-]*)(?=[\s/>]|$)/.test(line.slice(i, i + 64))
    ) {
      const tagEnd = findTagEnd(line, i + 1);
      if (tagEnd !== -1) {
        out += line.slice(i, tagEnd + 1);
        i = tagEnd + 1;
        continue;
      }
    }

    if (line.startsWith("<!--", i)) {
      if (line.startsWith("<!-->", i)) {
        i += 5;
        continue;
      }
      if (line.startsWith("<!--->", i)) {
        i += 6;
        continue;
      }
      const end = line.indexOf("-->", i + 4);
      if (end === -1) {
        return { text: out, inComment: true, openTicks: 0 };
      }
      i = end + 3;
      continue;
    }

    out += line[i] ?? "";
    i += 1;
  }

  return { text: out, inComment: comment, openTicks: ticksOpen };
}

function maskBlockCodeAndComments(body: string): string {
  const lines = body.split("\n");
  const out: string[] = [];
  let fenceChar = "";
  let fenceLen = 0;
  let inComment = false;
  let inHtmlBlock = false;
  let openTicks = 0;
  let canIndentCode = true;

  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx] ?? "";
    if (fenceLen > 0) {
      const closeMatch = /^[ ]{0,3}(`{3,}|~{3,})[ \t]*$/.exec(line);
      if (
        closeMatch?.[1] !== undefined &&
        closeMatch[1][0] === fenceChar &&
        closeMatch[1].length >= fenceLen
      ) {
        fenceChar = "";
        fenceLen = 0;
      }
      out.push("");
      openTicks = 0;
      canIndentCode = true;
      continue;
    }

    if (!inComment) {
      const opener = matchFenceOpener(line);
      if (opener !== null) {
        fenceChar = opener.ch;
        fenceLen = opener.len;
        openTicks = 0;
        inHtmlBlock = false;
        out.push("");
        canIndentCode = true;
        continue;
      }

      if (openTicks === 0 && canIndentCode && /^(?: {4}| {0,3}\t)/.test(line)) {
        out.push("");
        continue;
      }
    }

    if (!inComment && !inHtmlBlock && BLOCK_HTML_START_RE.test(line)) {
      inHtmlBlock = true;
      openTicks = 0;
    }

    let paraRest = "";
    if (
      !inComment &&
      !inHtmlBlock &&
      line.includes("`") &&
      !ATX_HEADING_RE.test(line) &&
      !BLOCK_HTML_START_RE.test(line)
    ) {
      const inLineBlockquote = BLOCKQUOTE_RE.test(line);
      const restLines: string[] = [];
      for (let j = idx + 1; j < lines.length; j += 1) {
        const nextLine = lines[j] ?? "";
        if (
          nextLine.trim() === "" ||
          matchFenceOpener(nextLine) !== null ||
          ATX_HEADING_RE.test(nextLine) ||
          BLOCK_HTML_START_RE.test(nextLine) ||
          LIST_ITEM_RE.test(nextLine) ||
          BLANK_BLOCKQUOTE_RE.test(nextLine) ||
          inLineBlockquote !== BLOCKQUOTE_RE.test(nextLine) ||
          isThematicBreak(nextLine)
        ) {
          break;
        }
        restLines.push(nextLine);
      }
      paraRest = restLines.join("\n");
    }

    const stripped = stripCommentsOnLine(line, inComment, inHtmlBlock ? 0 : openTicks, paraRest);
    inComment = stripped.inComment;
    openTicks = inHtmlBlock ? 0 : stripped.openTicks;
    out.push(stripped.text);

    const trimmed = stripped.text.trim();
    if (trimmed === "") {
      inHtmlBlock = false;
    }
    const isBlockBoundary =
      trimmed === "" ||
      ATX_HEADING_RE.test(stripped.text) ||
      SETEXT_UNDERLINE_RE.test(stripped.text) ||
      isThematicBreak(stripped.text);
    if (isBlockBoundary) {
      openTicks = 0;
    }
    canIndentCode = isBlockBoundary;
  }
  return out.join("\n");
}

function normalizeSetextHeadings(body: string): string {
  const lines = body.split("\n");
  const out: string[] = [];
  let para: string[] = [];
  let inListOrQuote = false;
  let inHtmlBlock = false;

  const flushPara = () => {
    for (const p of para) {
      out.push(p);
    }
    para = [];
  };

  for (const line of lines) {
    const trimmed = line.trim();
    if (trimmed === "") {
      flushPara();
      out.push(line);
      inListOrQuote = false;
      inHtmlBlock = false;
      continue;
    }

    if (inHtmlBlock) {
      flushPara();
      out.push(line);
      continue;
    }

    const underline = /^[ ]{0,3}(=+|-+)[ \t]*$/.exec(line);
    if (underline?.[1] !== undefined && para.length > 0) {
      const hashes = underline[1][0] === "=" ? "#" : "##";
      const joined = para.map((p) => p.trim()).join(" ");
      out.push(`${hashes} ${joined}`);
      para = [];
      inListOrQuote = false;
      continue;
    }

    if (isThematicBreak(line) || ATX_HEADING_RE.test(line)) {
      flushPara();
      out.push(line);
      inListOrQuote = false;
      continue;
    }

    if (BLOCK_HTML_START_RE.test(line)) {
      flushPara();
      out.push(line);
      inHtmlBlock = true;
      continue;
    }

    if (LIST_OR_QUOTE_RE.test(line)) {
      flushPara();
      out.push(line);
      inListOrQuote = true;
      continue;
    }

    if (inListOrQuote) {
      flushPara();
      out.push(line);
      continue;
    }

    para.push(line);
  }
  flushPara();
  return out.join("\n");
}

function maskInlineCodeInSegment(segment: string): string {
  let out = "";
  let i = 0;
  while (i < segment.length) {
    if (segment[i] === "\\" && i + 1 < segment.length) {
      out += segment.slice(i, i + 2);
      i += 2;
      continue;
    }
    if (segment[i] === "`") {
      let tickEnd = i;
      while (tickEnd < segment.length && segment[tickEnd] === "`") {
        tickEnd += 1;
      }
      const tickCount = tickEnd - i;
      const closeIdx = findExactBackticks(segment, tickEnd, tickCount);
      if (closeIdx !== -1) {
        const spanEnd = closeIdx + tickCount;
        // Preserve newlines inside masked spans so line boundaries stay intact.
        out += segment.slice(i, spanEnd).replace(/[^\n]/g, " ");
        i = spanEnd;
        continue;
      }
      out += segment.slice(i, tickEnd);
      i = tickEnd;
      continue;
    }
    out += segment[i] ?? "";
    i += 1;
  }
  return out;
}

function maskParagraphInlineCode(body: string): string {
  const lines = body.split("\n");
  const out: string[] = [];
  let para: string[] = [];
  let inHtmlBlock = false;
  let inBlockquote = false;

  const flushPara = () => {
    if (para.length === 0) {
      return;
    }
    out.push(maskInlineCodeInSegment(para.join("\n")));
    para = [];
  };

  for (const line of lines) {
    const isBlank = line.trim() === "";
    if (isBlank) {
      flushPara();
      inHtmlBlock = false;
      inBlockquote = false;
      out.push(line);
      continue;
    }

    if (inHtmlBlock) {
      out.push(line);
      continue;
    }

    if (BLOCK_HTML_START_RE.test(line)) {
      flushPara();
      inHtmlBlock = true;
      inBlockquote = false;
      out.push(line);
      continue;
    }

    if (ATX_HEADING_RE.test(line) || isThematicBreak(line)) {
      flushPara();
      inBlockquote = false;
      out.push(line);
      continue;
    }

    if (BLANK_BLOCKQUOTE_RE.test(line)) {
      flushPara();
      inBlockquote = true;
      out.push(line);
      continue;
    }

    if (BLOCKQUOTE_RE.test(line)) {
      if (!inBlockquote) {
        flushPara();
        inBlockquote = true;
      }
      para.push(line);
      continue;
    }

    if (inBlockquote) {
      flushPara();
      inBlockquote = false;
    }

    if (LIST_ITEM_RE.test(line)) {
      flushPara();
      para.push(line);
      continue;
    }

    para.push(line);
  }
  flushPara();
  return out.join("\n");
}

function splitInlineCodeSpans(
  text: string,
): { readonly isCode: boolean; readonly text: string }[] {
  const parts: { readonly isCode: boolean; readonly text: string }[] = [];
  let buf = "";
  let i = 0;

  while (i < text.length) {
    if (text[i] === "\\" && i + 1 < text.length) {
      buf += text.slice(i, i + 2);
      i += 2;
      continue;
    }
    if (text[i] === "`") {
      let tickEnd = i;
      while (tickEnd < text.length && text[tickEnd] === "`") {
        tickEnd += 1;
      }
      const tickCount = tickEnd - i;
      const closeIdx = findExactBackticks(text, tickEnd, tickCount);
      if (closeIdx !== -1) {
        if (buf !== "") {
          parts.push({ isCode: false, text: buf });
          buf = "";
        }
        let codeContent = text.slice(tickEnd, closeIdx);
        if (
          codeContent.length >= 2 &&
          codeContent.startsWith(" ") &&
          codeContent.endsWith(" ") &&
          codeContent.trim() !== ""
        ) {
          codeContent = codeContent.slice(1, -1);
        }
        parts.push({ isCode: true, text: codeContent });
        i = closeIdx + tickCount;
        continue;
      }
      buf += text.slice(i, tickEnd);
      i = tickEnd;
      continue;
    }
    buf += text[i] ?? "";
    i += 1;
  }

  if (buf !== "") {
    parts.push({ isCode: false, text: buf });
  }
  return parts;
}

function extractIdAttr(attrs: string): string {
  const attrRe = /([a-zA-Z_:][\w:.-]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
  for (const m of attrs.matchAll(attrRe)) {
    const name = m[1];
    if (name !== undefined && name.toLowerCase() === "id") {
      const val = m[2] ?? m[3] ?? m[4] ?? "";
      if (val !== "") {
        return val;
      }
    }
  }
  return "";
}

function stripHeadingMarkdown(text: string): string {
  return text
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/\*+([^*]+)\*+/g, "$1")
    .replace(/(^|[^\w])_{2,}([^_](?:[^_]|_[^_])*)_{2,}(?=$|[^\w])/g, "$1$2")
    .replace(/(^|[^\w])_([^_]+)_(?=$|[^\w])/g, "$1$2");
}

function extractHeadingTextWithCode(
  fragment: string,
  transformProse: (text: string) => string,
  stripMarkdown: boolean,
): { readonly raw: string; readonly display: string } {
  let raw = "";
  let display = "";
  let codeDepth = 0;
  let cursor = 0;

  const appendText = (chunk: string): void => {
    if (chunk === "") {
      return;
    }
    if (codeDepth > 0) {
      const decoded = decodeHtmlEntities(chunk);
      raw += decoded;
      display += decoded;
    } else {
      const cleaned = stripMarkdown ? stripHeadingMarkdown(chunk) : chunk;
      const decoded = decodeHtmlEntities(cleaned);
      raw += decoded;
      display += transformProse(decoded);
    }
  };

  while (cursor < fragment.length) {
    const lt = fragment.indexOf("<", cursor);
    if (lt === -1) {
      appendText(fragment.slice(cursor));
      break;
    }
    if (lt > cursor) {
      appendText(fragment.slice(cursor, lt));
    }

    const tagMatch = /^<(\/?)([A-Za-z][A-Za-z0-9:-]*)(?=[\s/>]|$)/.exec(
      fragment.slice(lt, lt + 64),
    );
    if (tagMatch === null) {
      appendText("<");
      cursor = lt + 1;
      continue;
    }

    const closeGt = findTagEnd(fragment, lt + 1);
    if (closeGt === -1) {
      appendText("<");
      cursor = lt + 1;
      continue;
    }

    const isClosing = tagMatch[1] === "/";
    const tagName = (tagMatch[2] ?? "").toLowerCase();
    // HTML5 `<code>` is a non-void element, so `/>` does not self-close it.
    if (tagName === "code") {
      if (isClosing) {
        if (codeDepth > 0) {
          codeDepth -= 1;
        }
      } else {
        codeDepth += 1;
      }
    }
    cursor = closeGt + 1;
  }

  return { raw, display };
}

export function collectDocOutline(
  rawBody: string,
  transformProse: (text: string) => string = (text) => text,
): DocOutline {
  const normalized = rawBody.replaceAll("\r\n", "\n");
  const prepared = maskParagraphInlineCode(
    normalizeSetextHeadings(maskBlockCodeAndComments(normalized)),
  );
  const anchors = new Set<string>();
  const seen = new Set<string>();
  const h2Headings: DocHeading[] = [];

  const htmlTagRe = /<([a-zA-Z][a-zA-Z0-9-]*)((?:[^<>"']|"[^"]*"|'[^']*')*)>/g;
  const tokenRe =
    /<h2\b((?:[^<>"']|"[^"]*"|'[^']*')*)>([\s\S]*?)<\/h2>|<([a-zA-Z][a-zA-Z0-9-]*)((?:[^<>"']|"[^"]*"|'[^']*')*)>|^[ ]{0,3}(#{1,6})[ \t]+(.+)$/gim;

  for (const match of prepared.matchAll(tokenRe)) {
    if (match[2] !== undefined) {
      const attrs = match[1] ?? "";
      const inner = match[2];
      const id = extractIdAttr(attrs);
      if (id !== "") {
        seen.add(id);
        anchors.add(id);
        const text = extractHeadingTextWithCode(inner, transformProse, false)
          .display.replace(/\s+/g, " ")
          .trim();
        if (text !== "") {
          h2Headings.push({ id, text });
        }
      }
      for (const nested of inner.matchAll(htmlTagRe)) {
        const nestedId = extractIdAttr(nested[2] ?? "");
        if (nestedId !== "") {
          seen.add(nestedId);
          anchors.add(nestedId);
        }
      }
      continue;
    }

    if (match[3] !== undefined) {
      const id = extractIdAttr(match[4] ?? "");
      if (id !== "") {
        seen.add(id);
        anchors.add(id);
      }
      continue;
    }

    const hashes = match[5];
    const rest = match[6];
    if (hashes !== undefined && rest !== undefined) {
      const level = hashes.length;
      const rawHeading = rest.replace(/[ \t]+#+[ \t]*$/, "");
      const parts = splitInlineCodeSpans(rawHeading).map((part) => {
        if (part.isCode) {
          return { raw: part.text, display: part.text };
        }
        for (const inlineTag of part.text.matchAll(htmlTagRe)) {
          const inlineId = extractIdAttr(inlineTag[2] ?? "");
          if (inlineId !== "") {
            seen.add(inlineId);
            anchors.add(inlineId);
          }
        }
        return extractHeadingTextWithCode(part.text, transformProse, true);
      });
      const clean = parts.map((part) => part.raw).join("");
      const base = slugifyHeading(clean);
      if (base !== "") {
        let candidate = base;
        let suffix = 1;
        while (seen.has(candidate)) {
          candidate = `${base}-${suffix}`;
          suffix += 1;
        }
        seen.add(candidate);
        anchors.add(candidate);
        const displayText = parts
          .map((part) => part.display)
          .join("")
          .trim();
        if (level === 2 && displayText !== "") {
          h2Headings.push({ id: candidate, text: displayText });
        }
      }
    }
  }

  return { anchors, h2Headings };
}

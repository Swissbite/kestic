// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Pure Markdown heading and HTML anchor extraction shared by Astro handbook pages
// (`site/src/pages/docs/[...slug].astro`) and the build-time link checker
// (`site/src/integrations/docs-links.ts`). Matches `build-stamp/src/docs.rs` and
// `github-slugger@2.0.0` without any Node.js or DOM dependencies.

export interface DocHeading {
  readonly id: string;
  readonly text: string;
}

export interface DocOutline {
  readonly anchors: Set<string>;
  readonly h2Headings: DocHeading[];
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
    } else if (ch === ">") {
      return i;
    }
  }
  return -1;
}

function stripHtmlTags(s: string): string {
  let out = "";
  let offset = 0;
  while (offset < s.length) {
    const lt = s.indexOf("<", offset);
    if (lt === -1) {
      out += s.slice(offset);
      break;
    }
    out += s.slice(offset, lt);
    const next = s[lt + 1] ?? "";
    const isTag =
      (next >= "a" && next <= "z") ||
      (next >= "A" && next <= "Z") ||
      next === "/" ||
      next === "!";
    if (isTag) {
      const end = findTagEnd(s, lt + 1);
      if (end !== -1) {
        offset = end + 1;
        continue;
      }
    }
    out += "<";
    offset = lt + 1;
  }
  return out;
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

function stripCommentsOnLine(
  line: string,
  inComment: boolean,
): { readonly text: string; readonly inComment: boolean } {
  let out = "";
  let i = 0;
  let comment = inComment;

  while (i < line.length) {
    if (comment) {
      const end = line.indexOf("-->", i);
      if (end === -1) {
        return { text: out, inComment: true };
      }
      comment = false;
      i = end + 3;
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
      const ticks = "`".repeat(tickCount);
      let closeIdx = line.indexOf(ticks, tickEnd);
      while (
        closeIdx !== -1 &&
        (line[closeIdx - 1] === "`" || line[closeIdx + tickCount] === "`")
      ) {
        closeIdx = line.indexOf(ticks, closeIdx + 1);
      }
      if (closeIdx !== -1) {
        const spanEnd = closeIdx + tickCount;
        out += line.slice(i, spanEnd);
        i = spanEnd;
        continue;
      }
      out += ticks;
      i = tickEnd;
      continue;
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
        return { text: out, inComment: true };
      }
      i = end + 3;
      continue;
    }

    out += line[i] ?? "";
    i += 1;
  }

  return { text: out, inComment: false };
}

function maskBlockCodeAndComments(body: string): string {
  const out: string[] = [];
  let fenceChar = "";
  let fenceLen = 0;
  let inComment = false;
  let canIndentCode = true;

  for (const line of body.split("\n")) {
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
      canIndentCode = true;
      continue;
    }

    if (!inComment) {
      const openFence = /^[ ]{0,3}(`{3,}|~{3,})(.*)$/.exec(line);
      if (openFence?.[1] !== undefined) {
        const marker = openFence[1];
        const info = openFence[2] ?? "";
        if (marker[0] !== "`" || !info.includes("`")) {
          fenceChar = marker[0] ?? "";
          fenceLen = marker.length;
          out.push("");
          canIndentCode = true;
          continue;
        }
      }

      if (canIndentCode && /^(?: {4}|\t)/.test(line)) {
        out.push("");
        continue;
      }
    }

    const stripped = stripCommentsOnLine(line, inComment);
    inComment = stripped.inComment;
    out.push(stripped.text);
    const trimmed = stripped.text.trim();
    const isAtx = /^[ ]{0,3}#{1,6}[ \t]/.test(stripped.text);
    canIndentCode = trimmed === "" || isAtx || isThematicBreak(stripped.text);
  }
  return out.join("\n");
}

function normalizeSetextHeadings(body: string): string {
  const lines = body.split("\n");
  const out: string[] = [];
  let para: string[] = [];
  let inListOrQuote = false;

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

    if (/^[ ]{0,3}(?:>|[-*+][ \t]|\d+[.)][ \t])/.test(line)) {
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

    const isBlockStarter =
      isThematicBreak(line) || /^[ ]{0,3}(?:#{1,6}[ \t]|<[a-zA-Z!/])/.test(line);
    if (isBlockStarter) {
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
      const ticks = "`".repeat(tickCount);
      let closeIdx = segment.indexOf(ticks, tickEnd);
      while (
        closeIdx !== -1 &&
        (segment[closeIdx - 1] === "`" || segment[closeIdx + tickCount] === "`")
      ) {
        closeIdx = segment.indexOf(ticks, closeIdx + 1);
      }
      if (closeIdx !== -1) {
        const spanEnd = closeIdx + tickCount;
        // Preserve newlines inside masked spans so line boundaries stay intact.
        out += segment.slice(i, spanEnd).replace(/[^\n]/g, " ");
        i = spanEnd;
        continue;
      }
      out += ticks;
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

  const flushPara = () => {
    if (para.length === 0) {
      return;
    }
    out.push(maskInlineCodeInSegment(para.join("\n")));
    para = [];
  };

  for (const line of lines) {
    const isBlank = line.trim() === "";
    const isAtx = /^[ ]{0,3}#{1,6}[ \t]/.test(line);
    if (isBlank || isAtx) {
      flushPara();
      out.push(line);
    } else {
      para.push(line);
    }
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
      const ticks = "`".repeat(tickCount);
      let closeIdx = text.indexOf(ticks, tickEnd);
      while (
        closeIdx !== -1 &&
        (text[closeIdx - 1] === "`" || text[closeIdx + tickCount] === "`")
      ) {
        closeIdx = text.indexOf(ticks, closeIdx + 1);
      }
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
      buf += ticks;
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

export function collectDocOutline(rawBody: string): DocOutline {
  const normalized = rawBody.replaceAll("\r\n", "\n");
  const prepared = maskParagraphInlineCode(
    normalizeSetextHeadings(maskBlockCodeAndComments(normalized)),
  );
  const anchors = new Set<string>();
  const seen = new Set<string>();
  const h2Headings: DocHeading[] = [];

  const htmlTagRe = /<([a-zA-Z][a-zA-Z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g;
  const tokenRe =
    /<h2\b((?:[^>"']|"[^"]*"|'[^']*')*)>([\s\S]*?)<\/h2>|<([a-zA-Z][a-zA-Z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>|^[ ]{0,3}(#{1,6})[ \t]+(.+)$/gim;

  for (const match of prepared.matchAll(tokenRe)) {
    if (match[2] !== undefined) {
      const attrs = match[1] ?? "";
      const inner = match[2];
      const id = extractIdAttr(attrs);
      if (id !== "") {
        seen.add(id);
        anchors.add(id);
        const text = decodeHtmlEntities(stripHtmlTags(inner))
          .replace(/\s+/g, " ")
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
      const clean = splitInlineCodeSpans(rawHeading)
        .map((part) => {
          if (part.isCode) {
            return part.text;
          }
          for (const inlineTag of part.text.matchAll(htmlTagRe)) {
            const inlineId = extractIdAttr(inlineTag[2] ?? "");
            if (inlineId !== "") {
              seen.add(inlineId);
              anchors.add(inlineId);
            }
          }
          return decodeHtmlEntities(
            stripHtmlTags(part.text)
              .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
              .replace(/\*+([^*]+)\*+/g, "$1")
              .replace(/(^|[^\w])_([^_]+)_(?=$|[^\w])/g, "$1$2"),
          );
        })
        .join("");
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
        const text = clean.trim();
        if (level === 2 && text !== "") {
          h2Headings.push({ id: candidate, text });
        }
      }
    }
  }

  return { anchors, h2Headings };
}

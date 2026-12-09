// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Registers a Sätteri mdast plugin that validates all internal `.md` and `#anchor`
// links under `site/src/content/docs/` and rewrites `.md` links to `/kestic/docs/...`.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";

interface SatteriLinkNode {
  type: "link";
  url: string;
}

interface SatteriContext {
  fileURL?: URL | string;
  setField(node: SatteriLinkNode, key: "url", value: string): void;
}

type SatteriPlugin = {
  link?: (node: SatteriLinkNode, ctx: SatteriContext) => void;
};

interface MarkdownProcessorConfig {
  processor?: {
    options?: {
      mdastPlugins?: SatteriPlugin[];
    };
  };
}

const docsRoot = fileURLToPath(new URL("../content/docs", import.meta.url));

function slugifyHeading(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N} _-]/gu, "")
    .replace(/ /g, "-");
}

function stripFrontmatter(raw: string): string {
  if (!raw.startsWith("---\n")) {
    return raw;
  }
  const closeIdx = raw.indexOf("\n---\n", 4);
  return closeIdx === -1 ? raw : raw.slice(closeIdx + 5);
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

function maskInlineCodeAndComments(
  line: string,
  maskCode: boolean,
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

    if (line.startsWith("<!--", i)) {
      const end = line.indexOf("-->", i + 4);
      if (end === -1) {
        return { text: out, inComment: true };
      }
      i = end + 3;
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
        out += maskCode ? " " : line.slice(i, spanEnd);
        i = spanEnd;
        continue;
      }
      out += ticks;
      i = tickEnd;
      continue;
    }

    out += line[i] ?? "";
    i += 1;
  }

  return { text: out, inComment: false };
}

function maskCodeAndComments(body: string): string {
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

    const isAtx = !inComment && /^[ ]{0,3}#{1,6}[ \t]/.test(line);
    const masked = maskInlineCodeAndComments(line, !isAtx, inComment);
    inComment = masked.inComment;
    out.push(masked.text);
    canIndentCode = line.trim() === "";
  }
  return out.join("\n");
}

function normalizeSetextHeadings(body: string): string {
  const lines = body.split("\n");
  const out: string[] = [];
  let para: string[] = [];

  const flushPara = () => {
    for (const p of para) {
      out.push(p);
    }
    para = [];
  };

  for (const line of lines) {
    const underline = /^[ ]{0,3}(=+|-+)[ \t]*$/.exec(line);
    if (underline?.[1] !== undefined && para.length > 0) {
      const hashes = underline[1][0] === "=" ? "#" : "##";
      const joined = para.map((p) => p.trim()).join(" ");
      out.push(`${hashes} ${joined}`);
      para = [];
      continue;
    }
    const isParaCandidate =
      line.trim() !== "" &&
      !/^[ ]{0,3}(?:#{1,6}[ \t]|>|[-*+][ \t]|\d+[.)][ \t]|<[a-zA-Z!/])/.test(line);
    if (isParaCandidate) {
      para.push(line);
    } else {
      flushPara();
      out.push(line);
    }
  }
  flushPara();
  return out.join("\n");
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

function collectAnchorsFromMarkdown(filePath: string): Set<string> {
  const raw = fs.readFileSync(filePath, "utf8").replaceAll("\r\n", "\n");
  const body = stripFrontmatter(raw);
  const prepared = normalizeSetextHeadings(maskCodeAndComments(body));
  const anchors = new Set<string>();
  const seen = new Set<string>();

  const htmlTagRe = /<([a-zA-Z][a-zA-Z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g;
  const anyTagStripRe = /<\/?[a-zA-Z][a-zA-Z0-9-]*(?:\s+(?:[^>"']|"[^"]*"|'[^']*')*)?\/?>/g;
  const tokenRe =
    /<([a-zA-Z][a-zA-Z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>|^[ ]{0,3}(#{1,6})[ \t]+(.+)$/gm;

  for (const match of prepared.matchAll(tokenRe)) {
    if (match[1] !== undefined) {
      const id = extractIdAttr(match[2] ?? "");
      if (id !== "") {
        seen.add(id);
        anchors.add(id);
      }
      continue;
    }

    const rest = match[4];
    if (rest !== undefined) {
      const rawHeading = rest.replace(/[ \t]+#+[ \t]*$/, "");
      const clean = rawHeading
        .split(/(`[^`]*`)/g)
        .map((part) => {
          if (part.startsWith("`") && part.endsWith("`") && part.length >= 2) {
            return part.slice(1, -1);
          }
          for (const inlineTag of part.matchAll(htmlTagRe)) {
            const inlineId = extractIdAttr(inlineTag[2] ?? "");
            if (inlineId !== "") {
              seen.add(inlineId);
              anchors.add(inlineId);
            }
          }
          return decodeHtmlEntities(
            part
              .replace(anyTagStripRe, "")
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
      }
    }
  }
  return anchors;
}

function toDocsHref(fromFile: string, rawUrl: string, base: string): string {
  const trimmed = rawUrl.trim();
  if (trimmed === "") {
    throw new Error(`${fromFile}: empty link URL`);
  }
  if (
    trimmed.startsWith("http://") ||
    trimmed.startsWith("https://") ||
    trimmed.startsWith("mailto:")
  ) {
    return trimmed;
  }

  if (trimmed.startsWith("#")) {
    const anchor = trimmed.slice(1);
    const anchors = collectAnchorsFromMarkdown(fromFile);
    if (!anchors.has(anchor)) {
      throw new Error(`${fromFile}: dead internal anchor '#${anchor}'`);
    }
    return trimmed;
  }

  const hashIdx = trimmed.indexOf("#");
  const pathPart = hashIdx === -1 ? trimmed : trimmed.slice(0, hashIdx);
  const hashPart = hashIdx === -1 ? "" : trimmed.slice(hashIdx);

  if (!pathPart.endsWith(".md")) {
    throw new Error(`${fromFile}: internal link '${trimmed}' must target a .md file or #anchor`);
  }

  const resolved = path.resolve(path.dirname(fromFile), pathPart);
  if (!resolved.startsWith(docsRoot + path.sep) && resolved !== docsRoot) {
    throw new Error(`${fromFile}: internal link '${trimmed}' escapes docs root`);
  }
  if (!fs.existsSync(resolved)) {
    throw new Error(`${fromFile}: dead internal link '${trimmed}'`);
  }
  if (hashIdx !== -1) {
    const anchor = hashPart.slice(1);
    const anchors = collectAnchorsFromMarkdown(resolved);
    if (anchor === "" || !anchors.has(anchor)) {
      throw new Error(`${fromFile}: dead internal anchor '#${anchor}' in link '${trimmed}'`);
    }
  }

  const rel = path.relative(docsRoot, resolved).replaceAll(path.sep, "/");
  const noExt = rel.replace(/\.md$/, "");
  const slug = noExt === "index" ? "" : noExt.replace(/\/index$/, "");
  const cleanBase = base.replace(/\/$/, "");
  return slug === "" ? `${cleanBase}/docs/${hashPart}` : `${cleanBase}/docs/${slug}/${hashPart}`;
}

export default function docsLinks(): AstroIntegration {
  return {
    name: "kestic-docs-links",
    hooks: {
      "astro:config:setup": ({ config }) => {
        const processor = (config.markdown as unknown as MarkdownProcessorConfig).processor;
        if (processor?.options === undefined) {
          return;
        }
        const plugins = processor.options.mdastPlugins ?? [];
        const base = config.base;
        plugins.push({
          link(node, ctx) {
            if (ctx.fileURL === undefined) {
              return;
            }
            const fromFile =
              ctx.fileURL instanceof URL ? fileURLToPath(ctx.fileURL) : fileURLToPath(new URL(ctx.fileURL));
            if (!fromFile.startsWith(docsRoot + path.sep)) {
              return;
            }
            ctx.setField(node, "url", toDocsHref(fromFile, node.url, base));
          },
        });
        processor.options.mdastPlugins = plugins;
      },
    },
  };
}

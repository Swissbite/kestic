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

function stripFencedCodeBlocks(body: string): string {
  const out: string[] = [];
  let fenceChar = "";
  let fenceLen = 0;

  for (const line of body.split("\n")) {
    const trimmed = line.trim();
    const fenceMatch = /^[ ]{0,3}(`{3,}|~{3,})/.exec(line);
    if (fenceMatch?.[1] !== undefined) {
      const marker = fenceMatch[1];
      if (fenceLen === 0) {
        fenceChar = marker[0] ?? "";
        fenceLen = marker.length;
        out.push("");
        continue;
      }
      if (marker[0] === fenceChar && marker.length >= fenceLen && trimmed === marker) {
        fenceChar = "";
        fenceLen = 0;
        out.push("");
        continue;
      }
    }
    out.push(fenceLen > 0 ? "" : line);
  }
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
  const withoutComments = stripFencedCodeBlocks(body).replace(/<!--[\s\S]*?-->/g, "");
  const anchors = new Set<string>();
  const seen = new Set<string>();

  const htmlTagRe = /<([a-zA-Z][a-zA-Z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g;
  const anyTagStripRe = /<\/?[a-zA-Z][a-zA-Z0-9-]*(?:\s+(?:[^>"']|"[^"]*"|'[^']*')*)?\/?>/g;
  const tokenRe =
    /<([a-zA-Z][a-zA-Z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>|^[ ]{0,3}(#{1,6})[ \t]+(.+)$/gm;

  for (const match of withoutComments.matchAll(tokenRe)) {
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

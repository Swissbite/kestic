// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Registers a Sätteri mdast plugin that validates all internal `.md` and `#anchor`
// links under `site/src/content/docs/` and rewrites `.md` links to `/kestic/docs/...`
// (or relative `.../index.html` paths in offline mode).

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { AstroIntegration } from "astro";
import { collectDocOutline } from "../docs-markdown.ts";

interface SatteriUrlNode {
  type: "link" | "definition";
  url: string;
}

interface SatteriContext {
  fileURL?: URL | string;
  setField(node: SatteriUrlNode, key: "url", value: string): void;
}

type SatteriPlugin = {
  link?: (node: SatteriUrlNode, ctx: SatteriContext) => void;
  definition?: (node: SatteriUrlNode, ctx: SatteriContext) => void;
};

interface MarkdownProcessorConfig {
  processor?: {
    options?: {
      mdastPlugins?: SatteriPlugin[];
    };
  };
}

const docsRoot = fileURLToPath(new URL("../content/docs", import.meta.url));

function stripFrontmatter(raw: string): string {
  if (!raw.startsWith("---\n")) {
    return raw;
  }
  const closeIdx = raw.indexOf("\n---\n", 4);
  return closeIdx === -1 ? raw : raw.slice(closeIdx + 5);
}

function collectAnchorsFromMarkdown(filePath: string): Set<string> {
  const raw = fs.readFileSync(filePath, "utf8").replaceAll("\r\n", "\n");
  return collectDocOutline(stripFrontmatter(raw)).anchors;
}

export interface DocsLinksOptions {
  readonly offline?: boolean;
}

function toDocsHref(
  fromFile: string,
  rawUrl: string,
  base: string,
  offline: boolean,
): string {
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
  if (offline) {
    const fromRel = path.relative(docsRoot, fromFile).replaceAll(path.sep, "/");
    const fromNoExt = fromRel.replace(/\.md$/, "");
    const fromSlug = fromNoExt === "index" ? "" : fromNoExt.replace(/\/index$/, "");
    const depth = fromSlug === "" ? 0 : fromSlug.split("/").length;
    const prefix = "../".repeat(depth);
    const targetPath = slug === "" ? `${prefix}index.html` : `${prefix}${slug}/index.html`;
    return `${targetPath}${hashPart}`;
  }
  const cleanBase = base.replace(/\/$/, "");
  return slug === "" ? `${cleanBase}/docs/${hashPart}` : `${cleanBase}/docs/${slug}/${hashPart}`;
}

export default function docsLinks(options: DocsLinksOptions = {}): AstroIntegration {
  const offline = options.offline === true;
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
        const rewriteUrl = (node: SatteriUrlNode, ctx: SatteriContext): void => {
          if (ctx.fileURL === undefined) {
            return;
          }
          const fromFile =
            ctx.fileURL instanceof URL
              ? fileURLToPath(ctx.fileURL)
              : fileURLToPath(new URL(ctx.fileURL));
          if (!fromFile.startsWith(docsRoot + path.sep)) {
            return;
          }
          ctx.setField(node, "url", toDocsHref(fromFile, node.url, base, offline));
        };
        plugins.push({
          link: rewriteUrl,
          definition: rewriteUrl,
        });
        processor.options.mdastPlugins = plugins;
      },
    },
  };
}

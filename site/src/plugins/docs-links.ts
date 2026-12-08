// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

interface MdastNode {
  type: string;
  url?: string;
  children?: MdastNode[];
}

interface VFileLike {
  history: string[];
}

const docsRoot = fileURLToPath(new URL("../content/docs", import.meta.url));

function visitLinks(node: MdastNode, fn: (link: MdastNode) => void): void {
  if (node.type === "link") {
    fn(node);
  }
  if (Array.isArray(node.children)) {
    for (const child of node.children) {
      visitLinks(child, fn);
    }
  }
}

function toDocsHref(fromFile: string, rawUrl: string): string {
  const trimmed = rawUrl.trim();
  if (
    trimmed.startsWith("http://") ||
    trimmed.startsWith("https://") ||
    trimmed.startsWith("mailto:") ||
    trimmed.startsWith("#") ||
    trimmed.startsWith("/")
  ) {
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

  const rel = path.relative(docsRoot, resolved).replaceAll(path.sep, "/");
  const noExt = rel.replace(/\.md$/, "");
  const slug = noExt === "index" ? "" : noExt.replace(/\/index$/, "");
  return slug === "" ? `/kestic/docs/${hashPart}` : `/kestic/docs/${slug}/${hashPart}`;
}

export default function remarkDocsLinks() {
  return function transformer(tree: MdastNode, file: VFileLike): void {
    const fromFile = file.history[0];
    if (!fromFile || !fromFile.startsWith(docsRoot + path.sep)) {
      return;
    }
    visitLinks(tree, (link) => {
      if (typeof link.url === "string") {
        link.url = toDocsHref(fromFile, link.url);
      }
    });
  };
}

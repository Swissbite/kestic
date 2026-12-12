// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Compiles `site/src/scripts/docs-nav.ts` into a self-contained classic script string for
// `<script is:inline>` embedding so both online Astro pages and offline `file://` HTML share
// the exact same TypeScript-authored client behavior with zero `.js` files in the repo and zero
// `<script type="module">` tags.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

function resolveDocsNavPath(): string {
  const fromMeta = fileURLToPath(new URL("./docs-nav.ts", import.meta.url));
  if (fs.existsSync(fromMeta)) {
    return fromMeta;
  }
  const fromCwd = path.resolve(process.cwd(), "src/scripts/docs-nav.ts");
  if (fs.existsSync(fromCwd)) {
    return fromCwd;
  }
  return path.resolve(process.cwd(), "site/src/scripts/docs-nav.ts");
}

let cachedScript: string | null = null;

export function compileDocsNavScript(): string {
  if (cachedScript !== null) {
    return cachedScript;
  }
  const sourcePath = resolveDocsNavPath();
  const source = fs.readFileSync(sourcePath, "utf8");
  const result = ts.transpileModule(source, {
    fileName: sourcePath,
    reportDiagnostics: true,
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
      strict: true,
      removeComments: true,
    },
  });
  const diagnostics = result.diagnostics ?? [];
  if (diagnostics.length > 0) {
    const messages = diagnostics.map((d) =>
      ts.flattenDiagnosticMessageText(d.messageText, "\n"),
    );
    throw new Error(`Failed to compile ${sourcePath}:\n${messages.join("\n")}`);
  }
  cachedScript = result.outputText.trim().replace(/<\/script/gi, "<\\/script");
  return cachedScript;
}

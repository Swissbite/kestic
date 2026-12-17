// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Shared TypeScript-to-classic-script transpiler for `<script is:inline>` blocks.

import ts from "typescript";

export function transpileInlineTypeScript(
  source: string,
  fileName: string,
  strict = true,
): string {
  const result = ts.transpileModule(source, {
    fileName,
    reportDiagnostics: true,
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
      strict,
      removeComments: true,
    },
  });
  const diagnostics = result.diagnostics ?? [];
  if (diagnostics.length > 0) {
    const messages = diagnostics.map((d) =>
      ts.flattenDiagnosticMessageText(d.messageText, "\n"),
    );
    throw new Error(`Failed to compile ${fileName}:\n${messages.join("\n")}`);
  }
  return result.outputText
    .trim()
    .replace(/<\/script/gi, "<\\/script")
    .replace(/<!--/g, "<\\!--");
}

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Browser language detection and saved-preference override for the showcase root page.
// Works purely from `localStorage` and `navigator.languages` without external dependencies.

import ts from "typescript";
import type { SiteLocale } from "./de-ch.ts";

export const LANG_STORAGE_KEY = "kestic-lang";

export function isSiteLocale(value: string | null | undefined): value is SiteLocale {
  return value === "en" || value === "de" || value === "de-ch";
}

export function resolvePreferredLocale(
  languages: readonly string[] | undefined,
  savedChoice: string | null,
): SiteLocale {
  if (savedChoice === "en" || savedChoice === "de" || savedChoice === "de-ch") {
    return savedChoice;
  }
  if (languages === undefined) {
    return "en";
  }
  for (const rawTag of languages) {
    const normalized = rawTag.trim().toLowerCase().replaceAll("_", "-");
    if (normalized === "") {
      continue;
    }
    const parts = normalized.split("-");
    const primary = parts[0];
    if (primary === "en") {
      return "en";
    }
    if (primary === "de") {
      for (let i = 1; i < parts.length; i += 1) {
        const sub = parts[i];
        if (sub === "ch" || sub === "li") {
          return "de-ch";
        }
      }
      return "de";
    }
  }
  return "en";
}

export function redirectPathForLocale(
  base: string,
  targetLocale: SiteLocale,
  search = "",
  hash = "",
): string | null {
  if (targetLocale === "en") {
    return null;
  }
  const cleanBase = base.replace(/\/$/, "");
  return `${cleanBase}/${targetLocale}/${search}${hash}`;
}

export function compileRootLangRedirectScript(base: string): string {
  const source = [
    "(() => {",
    `  const STORAGE_KEY = ${JSON.stringify(LANG_STORAGE_KEY)};`,
    `  const BASE = ${JSON.stringify(base)};`,
    resolvePreferredLocale.toString(),
    redirectPathForLocale.toString(),
    "  try {",
    "    let saved = null;",
    "    try {",
    "      saved = window.localStorage.getItem(STORAGE_KEY);",
    "    } catch {",
    "      saved = null;",
    "    }",
    "    const langs =",
    "      Array.isArray(navigator.languages) && navigator.languages.length > 0",
    "        ? navigator.languages",
    '        : typeof navigator.language === "string" && navigator.language !== ""',
    "          ? [navigator.language]",
    "          : [];",
    "    const target = redirectPathForLocale(",
    "      BASE,",
    "      resolvePreferredLocale(langs, saved),",
    "      window.location.search,",
    "      window.location.hash,",
    "    );",
    "    if (target !== null) {",
    "      window.location.replace(target);",
    "    }",
    "  } catch {",
    "    // Keep English fallback when browser APIs are unavailable.",
    "  }",
    "})();",
  ].join("\n");

  const result = ts.transpileModule(source, {
    fileName: "root-lang-redirect.ts",
    reportDiagnostics: true,
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.ESNext,
      strict: false,
      removeComments: true,
    },
  });
  const diagnostics = result.diagnostics ?? [];
  if (diagnostics.length > 0) {
    const messages = diagnostics.map((d) =>
      ts.flattenDiagnosticMessageText(d.messageText, "\n"),
    );
    throw new Error(`Failed to compile root language redirect script:\n${messages.join("\n")}`);
  }
  return result.outputText.trim().replace(/<\/script/gi, "<\\/script");
}

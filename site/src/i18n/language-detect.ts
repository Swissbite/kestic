// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Browser language detection and saved-preference override for the showcase root page.
// Works purely from `localStorage` and `navigator.languages` without external dependencies.

import { transpileInlineTypeScript } from "../scripts/inline-ts.ts";
import type { SiteLocale } from "./de-ch.ts";

export const LANG_STORAGE_KEY = "kestic-lang";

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
    if (normalized === "" || !/^[a-z0-9-]+$/.test(normalized)) {
      continue;
    }
    const parts = normalized.split("-");
    if (parts.some((p) => p === "")) {
      continue;
    }
    const primary = parts[0];
    if (primary === "en") {
      return "en";
    }
    if (primary === "de") {
      for (let i = 1; i < parts.length; i += 1) {
        const sub = parts[i];
        if (sub === undefined || sub.length <= 1) {
          break;
        }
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
    '    const proto = window.location.protocol;',
    '    if (proto !== "http:" && proto !== "https:") {',
    "      return;",
    "    }",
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
    "      const resolved = new URL(target, window.location.href);",
    "      if (resolved.origin === window.location.origin) {",
    "        window.location.replace(target);",
    "      }",
    "    }",
    "  } catch {",
    "    // Keep English fallback when browser APIs are unavailable.",
    "  }",
    "})();",
  ].join("\n");

  return transpileInlineTypeScript(source, "root-lang-redirect.ts", false);
}

export function compileLangSwitcherScript(): string {
  const source = [
    "(() => {",
    `  const STORAGE_KEY = ${JSON.stringify(LANG_STORAGE_KEY)};`,
    "  try {",
    "    const proto = window.location.protocol;",
    '    if (proto !== "http:" && proto !== "https:") {',
    "      return;",
    "    }",
    "  } catch {",
    "    return;",
    "  }",
    '  for (const link of document.querySelectorAll("a[data-lang-choice]")) {',
    '    link.addEventListener("click", (event) => {',
    "      if (",
    "        event &&",
    "        (event.defaultPrevented ||",
    "          (typeof event.button === \"number\" && event.button !== 0) ||",
    "          event.metaKey ||",
    "          event.ctrlKey ||",
    "          event.shiftKey ||",
    "          event.altKey)",
    "      ) {",
    "        return;",
    "      }",
    '      const choice = link.dataset["langChoice"];',
    '      if (choice === "en" || choice === "de" || choice === "de-ch") {',
    "        try {",
    "          window.localStorage.setItem(STORAGE_KEY, choice);",
    "        } catch {",
    "          // Storage blocked: the current navigation still switches the page.",
    "        }",
    "      }",
    "    });",
    "  }",
    "})();",
  ].join("\n");

  return transpileInlineTypeScript(source, "showcase-lang-switcher.ts", false);
}

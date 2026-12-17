// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import {
  LANG_STORAGE_KEY,
  compileLangSwitcherScript,
  compileRootLangRedirectScript,
  redirectPathForLocale,
  resolvePreferredLocale,
} from "./language-detect.ts";

// AC-M9-217-3 (a): browser language mapping (de-CH/de-LI -> de-ch, other de* -> de, else en).
test("AC-M9-217-3 (a): resolvePreferredLocale maps browser languages to de-ch, de, or en", () => {
  assert.equal(resolvePreferredLocale(["de-CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de-LI"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de-Latn-CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de_CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de-AT"], null), "de");
  assert.equal(resolvePreferredLocale(["de-DE"], null), "de");
  assert.equal(resolvePreferredLocale(["de-DE-x-ch"], null), "de");
  assert.equal(resolvePreferredLocale(["de"], null), "de");
  assert.equal(resolvePreferredLocale(["fr-CH"], null), "en");
  assert.equal(resolvePreferredLocale(["fr-CH", "de-CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["en-US", "de-CH"], null), "en");
  assert.equal(resolvePreferredLocale([], null), "en");
  assert.equal(resolvePreferredLocale(undefined, null), "en");
});

// AC-M9-217-3 (a): saved choice in localStorage wins over navigator.languages.
test("AC-M9-217-3 (a): resolvePreferredLocale gives saved choice priority over browser languages", () => {
  assert.equal(resolvePreferredLocale(["de-CH"], "en"), "en");
  assert.equal(resolvePreferredLocale(["en-US"], "de"), "de");
  assert.equal(resolvePreferredLocale(["de-AT"], "de-ch"), "de-ch");
  assert.equal(resolvePreferredLocale(["de-CH"], "fr"), "de-ch");
});

// AC-M9-217-3 (a): localized redirect path preserves search and hash, returns null for en.
test("AC-M9-217-3 (a): redirectPathForLocale builds localized target path and preserves query and hash", () => {
  assert.equal(redirectPathForLocale("/kestic", "en", "?a=1", "#install"), null);
  assert.equal(redirectPathForLocale("/kestic", "de", "?a=1", "#install"), "/kestic/de/?a=1#install");
  assert.equal(redirectPathForLocale("/kestic/", "de-ch", "", "#how"), "/kestic/de-ch/#how");
  assert.equal(redirectPathForLocale("/", "de", "", ""), "/de/");
});

function runCompiledRedirect(opts: {
  base: string;
  languages?: string[];
  language?: string;
  saved?: string | null;
  throwOnStorage?: boolean;
  search?: string;
  hash?: string;
}): string | null {
  let replacedWith: string | null = null;
  const script = compileRootLangRedirectScript(opts.base);
  const sandbox = {
    navigator: {
      languages: opts.languages,
      language: opts.language,
    },
    window: {
      localStorage: {
        getItem(key: string) {
          assert.equal(key, LANG_STORAGE_KEY);
          if (opts.throwOnStorage) {
            throw new Error("storage disabled");
          }
          return opts.saved ?? null;
        },
      },
      location: {
        search: opts.search ?? "",
        hash: opts.hash ?? "",
        replace(url: string) {
          replacedWith = url;
        },
      },
    },
  };
  vm.runInNewContext(script, sandbox);
  return replacedWith;
}

// AC-M9-217-3 (a): compiled root inline script executes cleanly in browser sandbox.
test("AC-M9-217-3 (a): compiled inline root script redirects according to navigator.languages and localStorage", () => {
  assert.equal(runCompiledRedirect({ base: "/kestic", languages: ["de-CH"] }), "/kestic/de-ch/");
  assert.equal(
    runCompiledRedirect({ base: "/kestic", languages: ["de-AT"], search: "?v=1", hash: "#setup" }),
    "/kestic/de/?v=1#setup",
  );
  assert.equal(runCompiledRedirect({ base: "/kestic", languages: ["fr-CH"] }), null);
  assert.equal(runCompiledRedirect({ base: "/kestic", languages: ["de-CH"], saved: "en" }), null);
  assert.equal(runCompiledRedirect({ base: "/kestic", languages: ["en-US"], saved: "de" }), "/kestic/de/");
  assert.equal(
    runCompiledRedirect({ base: "/kestic", language: "de-LI", throwOnStorage: true }),
    "/kestic/de-ch/",
  );
});

// AC-M9-217-4 (b): showcase language switcher script stores explicit choice in localStorage.
test("AC-M9-217-4 (b): compiled showcase language switcher script persists kestic-lang on click", () => {
  const stored = new Map<string, string>();
  const listeners = new Map<string, () => void>();
  const links = [
    { dataset: { langChoice: "en" }, addEventListener: (e: string, fn: () => void) => listeners.set(`en:${e}`, fn) },
    { dataset: { langChoice: "de" }, addEventListener: (e: string, fn: () => void) => listeners.set(`de:${e}`, fn) },
    { dataset: { langChoice: "de-ch" }, addEventListener: (e: string, fn: () => void) => listeners.set(`de-ch:${e}`, fn) },
  ];
  vm.runInNewContext(compileLangSwitcherScript(), {
    document: {
      querySelectorAll: (sel: string) => (sel === "a[data-lang-choice]" ? links : []),
    },
    window: {
      localStorage: {
        setItem: (key: string, val: string) => {
          stored.set(key, val);
        },
      },
    },
  });

  listeners.get("de-ch:click")?.();
  assert.equal(stored.get(LANG_STORAGE_KEY), "de-ch");
  listeners.get("en:click")?.();
  assert.equal(stored.get(LANG_STORAGE_KEY), "en");
});

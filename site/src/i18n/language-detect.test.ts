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
  // Whitespace, mixed case, singletons, variants, and malformed/hostile tags.
  assert.equal(resolvePreferredLocale(["", "  ", " de-CH "], null), "de-ch");
  assert.equal(resolvePreferredLocale(["DE-ch"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["EN-gb", "de-CH"], null), "en");
  assert.equal(resolvePreferredLocale(["de-DE-u-rg-chzzzz"], null), "de");
  assert.equal(resolvePreferredLocale(["de-CH-1996"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de--ch"], null), "en");
  assert.equal(resolvePreferredLocale(["den-CH"], null), "en");
  assert.equal(resolvePreferredLocale(["de-../etc", "de-AT"], null), "de");
});

// AC-M9-217-3 (a): saved choice in localStorage wins over navigator.languages.
test("AC-M9-217-3 (a): resolvePreferredLocale gives saved choice priority over browser languages", () => {
  assert.equal(resolvePreferredLocale(["de-CH"], "en"), "en");
  assert.equal(resolvePreferredLocale(["en-US"], "de"), "de");
  assert.equal(resolvePreferredLocale(["de-AT"], "de-ch"), "de-ch");
  assert.equal(resolvePreferredLocale(["de-CH"], "fr"), "de-ch");
  assert.equal(resolvePreferredLocale(["de-CH"], ""), "de-ch");
  assert.equal(resolvePreferredLocale(["de-CH"], "DE"), "de-ch");
  assert.equal(resolvePreferredLocale(["de-CH"], "de-CH"), "de-ch");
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
  protocol?: string;
  origin?: string;
  languages?: string[];
  language?: string;
  saved?: string | null;
  throwOnStorage?: boolean;
  throwOnStorageGetter?: boolean;
  search?: string;
  hash?: string;
}): string | null {
  let replacedWith: string | null = null;
  const script = compileRootLangRedirectScript(opts.base);
  const origin = opts.origin ?? "https://swissbite.github.io";
  const windowObj: Record<string, unknown> = {
    location: {
      protocol: opts.protocol ?? "https:",
      origin,
      href: `${origin}${opts.base}/`,
      search: opts.search ?? "",
      hash: opts.hash ?? "",
      replace(url: string) {
        replacedWith = url;
      },
    },
  };
  if (opts.throwOnStorageGetter) {
    Object.defineProperty(windowObj, "localStorage", {
      get() {
        throw new Error("SecurityError: localStorage getter blocked");
      },
    });
  } else {
    windowObj["localStorage"] = {
      getItem(key: string) {
        assert.equal(key, LANG_STORAGE_KEY);
        if (opts.throwOnStorage) {
          throw new Error("storage disabled");
        }
        return opts.saved ?? null;
      },
    };
  }
  const sandbox = {
    URL,
    navigator: {
      languages: opts.languages,
      language: opts.language,
    },
    window: windowObj,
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
  // Empty navigator.languages falls back to navigator.language; storage getter throwing is handled.
  assert.equal(
    runCompiledRedirect({ base: "/kestic", languages: [], language: "de-AT", throwOnStorageGetter: true }),
    "/kestic/de/",
  );
  // file:// protocol never triggers an online redirect.
  assert.equal(
    runCompiledRedirect({ base: "/kestic", protocol: "file:", origin: "null", languages: ["de-CH"] }),
    null,
  );
  // Escapes HTML5 script-closing / comment sequences in serialized literals.
  const escapedScript = compileRootLangRedirectScript("/kestic</script><!--");
  assert.ok(!escapedScript.includes("</script"));
  assert.ok(!escapedScript.includes("<!--"));
});

// AC-M9-217-4 (b): showcase language switcher script stores explicit choice in localStorage.
test("AC-M9-217-4 (b): compiled showcase language switcher script persists kestic-lang on click", () => {
  const stored = new Map<string, string>();
  const listeners = new Map<string, (ev?: unknown) => void>();
  const links = [
    { dataset: { langChoice: "en" }, addEventListener: (e: string, fn: (ev?: unknown) => void) => listeners.set(`en:${e}`, fn) },
    { dataset: { langChoice: "de" }, addEventListener: (e: string, fn: (ev?: unknown) => void) => listeners.set(`de:${e}`, fn) },
    { dataset: { langChoice: "de-ch" }, addEventListener: (e: string, fn: (ev?: unknown) => void) => listeners.set(`de-ch:${e}`, fn) },
    { dataset: { langChoice: "fr" }, addEventListener: (e: string, fn: (ev?: unknown) => void) => listeners.set(`fr:${e}`, fn) },
  ];
  vm.runInNewContext(compileLangSwitcherScript(), {
    document: {
      querySelectorAll: (sel: string) => (sel === "a[data-lang-choice]" ? links : []),
    },
    window: {
      location: { protocol: "https:" },
      localStorage: {
        setItem: (key: string, val: string) => {
          stored.set(key, val);
        },
      },
    },
  });

  listeners.get("de-ch:click")?.({ button: 0, defaultPrevented: false });
  assert.equal(stored.get(LANG_STORAGE_KEY), "de-ch");
  listeners.get("de:click")?.({ button: 0, defaultPrevented: false });
  assert.equal(stored.get(LANG_STORAGE_KEY), "de");
  listeners.get("en:click")?.({ button: 0, defaultPrevented: false });
  assert.equal(stored.get(LANG_STORAGE_KEY), "en");

  // Negative cases: unknown choice, modified/middle/defaultPrevented click must not overwrite storage.
  listeners.get("fr:click")?.({ button: 0, defaultPrevented: false });
  assert.equal(stored.get(LANG_STORAGE_KEY), "en");
  listeners.get("de-ch:click")?.({ button: 0, ctrlKey: true });
  listeners.get("de-ch:click")?.({ button: 1 });
  listeners.get("de-ch:click")?.({ button: 0, defaultPrevented: true });
  assert.equal(stored.get(LANG_STORAGE_KEY), "en");

  // Storage throwing SecurityError / QuotaExceededError does not throw out of click handler.
  const errListeners = new Map<string, (ev?: unknown) => void>();
  vm.runInNewContext(compileLangSwitcherScript(), {
    document: {
      querySelectorAll: () => [
        { dataset: { langChoice: "de" }, addEventListener: (e: string, fn: (ev?: unknown) => void) => errListeners.set(e, fn) },
      ],
    },
    window: {
      location: { protocol: "https:" },
      localStorage: {
        setItem() {
          throw new Error("QuotaExceededError");
        },
      },
    },
  });
  assert.doesNotThrow(() => errListeners.get("click")?.({ button: 0 }));

  // file:// does not attach storage writes.
  const fileStored = new Map<string, string>();
  const fileListeners = new Map<string, (ev?: unknown) => void>();
  vm.runInNewContext(compileLangSwitcherScript(), {
    document: {
      querySelectorAll: () => [
        { dataset: { langChoice: "de" }, addEventListener: (e: string, fn: (ev?: unknown) => void) => fileListeners.set(e, fn) },
      ],
    },
    window: {
      location: { protocol: "file:" },
      localStorage: {
        setItem: (k: string, v: string) => fileStored.set(k, v),
      },
    },
  });
  assert.equal(fileListeners.has("click"), false);
});

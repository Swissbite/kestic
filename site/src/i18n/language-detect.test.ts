// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import {
  LANG_STORAGE_KEY,
  compileRootLangRedirectScript,
  redirectPathForLocale,
  resolvePreferredLocale,
} from "./language-detect.ts";

test("resolvePreferredLocale maps browser languages to de-ch, de, or en", () => {
  assert.equal(resolvePreferredLocale(["de-CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de-LI"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de-Latn-CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de_CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["de-AT"], null), "de");
  assert.equal(resolvePreferredLocale(["de-DE"], null), "de");
  assert.equal(resolvePreferredLocale(["de"], null), "de");
  assert.equal(resolvePreferredLocale(["fr-CH"], null), "en");
  assert.equal(resolvePreferredLocale(["fr-CH", "de-CH"], null), "de-ch");
  assert.equal(resolvePreferredLocale(["en-US", "de-CH"], null), "en");
  assert.equal(resolvePreferredLocale([], null), "en");
  assert.equal(resolvePreferredLocale(undefined, null), "en");
});

test("resolvePreferredLocale gives saved choice priority over browser languages", () => {
  assert.equal(resolvePreferredLocale(["de-CH"], "en"), "en");
  assert.equal(resolvePreferredLocale(["en-US"], "de"), "de");
  assert.equal(resolvePreferredLocale(["de-AT"], "de-ch"), "de-ch");
  assert.equal(resolvePreferredLocale(["de-CH"], "fr"), "de-ch");
});

test("redirectPathForLocale builds localized target path and preserves query and hash", () => {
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

test("compiled inline root script redirects according to navigator.languages and localStorage", () => {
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

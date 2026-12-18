// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import test from "node:test";
import { DE_SHOWCASE } from "./de.ts";
import { transformSwissGermanStrings } from "./de-ch.ts";
import { EN_SHOWCASE } from "./en.ts";
import {
  deriveSwissGermanShowcase,
  getShowcaseTexts,
  localeDocsHref,
  localeHomeHref,
} from "./showcase.ts";
import { extractTemplateTokens, parseTemplate } from "./template.ts";

function collectLeafStrings(value: unknown, prefix = ""): Array<{ path: string; text: string }> {
  if (typeof value === "string") {
    return [{ path: prefix, text: value }];
  }
  if (Array.isArray(value)) {
    return value.flatMap((item, idx) => collectLeafStrings(item, `${prefix}[${idx}]`));
  }
  if (value !== null && typeof value === "object") {
    return Object.entries(value).flatMap(([k, v]) =>
      collectLeafStrings(v, prefix === "" ? k : `${prefix}.${k}`),
    );
  }
  return [];
}

// AC-M9-217-1 (a): typed en, de, and de-ch showcase dictionaries expose identical key paths.
test("AC-M9-217-1 (a): en, de, and de-ch showcase dictionaries expose identical key paths", () => {
  const enLeaves = collectLeafStrings(EN_SHOWCASE);
  const deLeaves = collectLeafStrings(DE_SHOWCASE);
  const deChLeaves = collectLeafStrings(getShowcaseTexts("de-ch"));

  assert.deepEqual(
    deLeaves.map((l) => l.path),
    enLeaves.map((l) => l.path),
  );
  assert.deepEqual(
    deChLeaves.map((l) => l.path),
    enLeaves.map((l) => l.path),
  );

  for (const leaf of [...enLeaves, ...deLeaves, ...deChLeaves]) {
    assert.ok(leaf.text.trim().length > 0, `empty string at ${leaf.path}`);
  }
});

test("en, de, and de-ch showcase dictionaries have identical placeholder tokens and transformSwissGermanStrings preserves tokens", () => {
  const enLeaves = collectLeafStrings(EN_SHOWCASE);
  const deLeaves = collectLeafStrings(DE_SHOWCASE);
  const deChLeaves = collectLeafStrings(getShowcaseTexts("de-ch"));

  for (let i = 0; i < enLeaves.length; i += 1) {
    const enLeaf = enLeaves[i]!;
    const deLeaf = deLeaves[i]!;
    const deChLeaf = deChLeaves[i]!;
    const enTokens = extractTemplateTokens(enLeaf.text).sort();
    const deTokens = extractTemplateTokens(deLeaf.text).sort();
    const deChTokens = extractTemplateTokens(deChLeaf.text).sort();
    assert.deepEqual(
      deTokens,
      enTokens,
      `placeholder token mismatch between en and de at ${enLeaf.path}`,
    );
    assert.deepEqual(
      deChTokens,
      enTokens,
      `placeholder token mismatch between en and de-ch at ${enLeaf.path}`,
    );
  }

  const transformed = transformSwissGermanStrings({
    sample: "Größe {aptUrl} schließen — {keyring} (25 %)",
  });
  assert.equal(transformed.sample, "Grösse {aptUrl} schliessen — {keyring} (25%)");
  assert.deepEqual(parseTemplate("Hello {restic}!", ["restic"]), [
    { kind: "text", value: "Hello " },
    { kind: "token", key: "restic" },
    { kind: "text", value: "!" },
  ]);
});

// AC-M9-217-1 (b): de-ch derives from de with ß->ss, „…“->«…», %1%, and optional overrides.
test("AC-M9-217-1 (b): de-ch showcase dictionary converts ß, German quotes, spaced percentages, and keeps overrides", () => {
  const ch = getShowcaseTexts("de-ch");
  assert.equal(ch.htmlLang, "de-CH");
  assert.equal(ch.ogLocale, "de_CH");
  assert.equal(ch.windowFrame.enlargeLabel, "Vergrössern");
  assert.equal(ch.lightbox.close, "Schliessen");
  assert.ok(ch.how.commandComment.includes("«Jetzt sichern»"));
  assert.ok(ch.how.commandComment.includes("«Befehl anzeigen»"));

  for (const leaf of collectLeafStrings(ch)) {
    assert.ok(!leaf.text.includes("ß"), `unexpected eszett in de-ch at ${leaf.path}: ${leaf.text}`);
    assert.ok(!leaf.text.includes("„"), `unexpected „ in de-ch at ${leaf.path}: ${leaf.text}`);
    assert.ok(!leaf.text.includes("“"), `unexpected “ in de-ch at ${leaf.path}: ${leaf.text}`);
  }

  const overridden = deriveSwissGermanShowcase(
    {
      ...DE_SHOWCASE,
      hero: {
        ...DE_SHOWCASE.hero,
        title: "Größe schließen (25 %)",
      },
    },
    { htmlLang: "de-CH", ogLocale: "de_CH", skipToContent: "Direkt zum Inhalt" },
  );
  assert.equal(overridden.hero.title, "Grösse schliessen (25%)");
  assert.equal(overridden.skipToContent, "Direkt zum Inhalt");
});

// AC-M9-217-4 (a): showcase and handbook cross-links stay in the active locale.
test("AC-M9-217-4 (a): localeHomeHref and localeDocsHref resolve localized showcase and handbook paths", () => {
  assert.equal(localeHomeHref("/kestic", "en"), "/kestic/");
  assert.equal(localeHomeHref("/kestic/", "de"), "/kestic/de/");
  assert.equal(localeHomeHref("/kestic", "de-ch"), "/kestic/de-ch/");

  assert.equal(localeDocsHref("/kestic", "en"), "/kestic/docs/");
  assert.equal(localeDocsHref("/kestic/", "de"), "/kestic/de/docs/");
  assert.equal(localeDocsHref("/kestic", "de-ch"), "/kestic/de-ch/docs/");
  assert.equal(localeHomeHref("/", "en"), "/");
  assert.equal(localeHomeHref("/", "de-ch"), "/de-ch/");
  assert.equal(localeDocsHref("/", "de"), "/de/docs/");
});

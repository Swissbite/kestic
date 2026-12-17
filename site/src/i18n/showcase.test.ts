// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import test from "node:test";
import { DE_SHOWCASE } from "./de.ts";
import { EN_SHOWCASE } from "./en.ts";
import { deriveSwissGermanShowcase, getShowcaseTexts, localeDocsHref, localeHomeHref } from "./showcase.ts";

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

test("en, de, and de-ch showcase dictionaries expose identical key paths", () => {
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

  // `hero.downloadReleasePrefix` is intentionally empty in German where the version leads the label.
  const allowedEmpty = new Set(["hero.downloadReleasePrefix"]);
  for (const leaf of [...enLeaves, ...deLeaves, ...deChLeaves]) {
    if (!allowedEmpty.has(leaf.path)) {
      assert.ok(leaf.text.trim().length > 0, `empty string at ${leaf.path}`);
    }
  }
});

test("de-ch showcase dictionary converts ß, German quotes, spaced percentages, and keeps overrides", () => {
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

test("showcase copy avoids forbidden glossary and jargon words", () => {
  const forbidden =
    /\b(?:profile|profiles|profil|advanced[- ]mode|advanced[- ]modus|backup[- ]?job|job|jobs|ignore[- ]?(?:file|files|list|rule|rules|pattern|patterns|datei|liste|regel|regeln)|MVP|secret-free|zero-knowledge|game-changer)\b/i;
  for (const locale of ["en", "de", "de-ch"] as const) {
    for (const leaf of collectLeafStrings(getShowcaseTexts(locale))) {
      assert.equal(
        forbidden.test(leaf.text),
        false,
        `forbidden term in ${locale} at ${leaf.path}: ${leaf.text}`,
      );
    }
  }
});

test("localeHomeHref and localeDocsHref resolve localized showcase and handbook paths", () => {
  assert.equal(localeHomeHref("/kestic", "en"), "/kestic/");
  assert.equal(localeHomeHref("/kestic/", "de"), "/kestic/de/");
  assert.equal(localeHomeHref("/kestic", "de-ch"), "/kestic/de-ch/");

  assert.equal(localeDocsHref("/kestic", "en"), "/kestic/docs/");
  assert.equal(localeDocsHref("/kestic/", "de"), "/kestic/de/docs/");
  assert.equal(localeDocsHref("/kestic", "de-ch"), "/kestic/de-ch/docs/");
});

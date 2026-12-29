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
  resolveStatusRelease,
  selectNewestReleaseTag,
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
  const expectedPlaceholders: Record<string, readonly string[]> = {
    "hero.lede": ["restic"],
    "hero.downloadRelease": ["tag"],
    "how.subtitle": ["copyShell", "showCommand"],
    "how.note": ["envVar"],
    "install.releaseLead": ["tag"],
    "install.fallbackLead": ["releases"],
    "install.discoverNote": ["deb"],
    "install.aptBody": ["aptUrl", "keyring"],
    "status.title": ["tag"],
    "status.releaseHighlights": ["tag"],
    "footer.disclaimer": ["restic"],
  };

  for (const [locale, dict] of [
    ["en", EN_SHOWCASE],
    ["de", DE_SHOWCASE],
    ["de-ch", getShowcaseTexts("de-ch")],
  ] as const) {
    for (const leaf of collectLeafStrings(dict)) {
      const expected = [...(expectedPlaceholders[leaf.path] ?? [])].sort();
      const actual = extractTemplateTokens(leaf.text).sort();
      assert.deepEqual(
        actual,
        expected,
        `placeholder token mismatch in ${locale} at ${leaf.path}`,
      );
      if (expected.length > 0) {
        parseTemplate(leaf.text, expected);
      } else {
        assert.ok(!leaf.text.includes("{") && !leaf.text.includes("}"), `unexpected brace in ${locale} at ${leaf.path}`);
      }
    }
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
  assert.throws(() => parseTemplate("Hello {unknown}!", ["restic"]), /Unknown template placeholder/);
  assert.throws(() => parseTemplate("Install", ["aptUrl", "keyring"]), /Missing template placeholder/);
  assert.throws(() => parseTemplate("Use {apt-url}", ["aptUrl"]), /Malformed template placeholder/);
  assert.throws(() => parseTemplate("Use {{tag}}", ["tag"]), /Malformed template placeholder/);
  assert.throws(() => parseTemplate("Download {tag", ["tag"]), /Malformed template placeholder/);
  assert.throws(() => parseTemplate("{}", ["tag"]), /Malformed template placeholder/);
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

test("status releases have non-empty en, de, and de-ch parity and resolve matching release.tag", () => {
  const releasesUrl = "https://github.com/Swissbite/kestic/releases";
  const enTags = Object.keys(EN_SHOWCASE.status.releases);
  const deTags = Object.keys(DE_SHOWCASE.status.releases);
  const deChTags = Object.keys(getShowcaseTexts("de-ch").status.releases);
  assert.ok(enTags.length > 0);
  for (const tag of enTags) {
    assert.match(tag, /^v[0-9]+\.[0-9]+\.[0-9]+$/);
  }
  assert.deepEqual(deTags, enTags);
  assert.deepEqual(deChTags, enTags);

  const v0103Url = "https://github.com/Swissbite/kestic/releases/tag/v0.10.3";
  const expected0103Ids = [
    "v0.10.3",
    "v0.10.2",
    "v0.10.1",
    "v0.10.0",
    "v0.9.2",
    "v0.9.1",
    "v0.9.0",
    "v0.8.0",
    "v0.7.1",
    "M7",
    "M6",
    "M5",
    "M4",
    "M3",
    "M2",
    "M1",
    "M0",
  ];
  const en0103 = resolveStatusRelease(
    getShowcaseTexts("en").status,
    { tag: "v0.10.3", url: v0103Url },
    releasesUrl,
  );
  assert.equal(en0103.tag, "v0.10.3");
  assert.equal(en0103.title, "Release v0.10.3");
  assert.equal(en0103.summary, EN_SHOWCASE.status.releases["v0.10.3"]?.summary);
  assert.equal(en0103.releaseHighlightsLabel, "v0.10.3 release highlights");
  assert.equal(en0103.releaseHighlightsUrl, v0103Url);
  assert.equal(en0103.releaseHistorySummary, "Release history");
  assert.deepEqual(en0103.milestones.map((m) => m.id), expected0103Ids);

  const de0103 = resolveStatusRelease(
    getShowcaseTexts("de").status,
    { tag: "v0.10.3", url: v0103Url },
    releasesUrl,
  );
  assert.equal(de0103.tag, "v0.10.3");
  assert.equal(de0103.title, "Release v0.10.3");
  assert.equal(de0103.summary, DE_SHOWCASE.status.releases["v0.10.3"]?.summary);
  assert.equal(de0103.releaseHighlightsLabel, "Highlights von v0.10.3 (Englisch)");
  assert.equal(de0103.releaseHighlightsUrl, v0103Url);
  assert.equal(de0103.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(de0103.milestones.map((m) => m.id), expected0103Ids);

  const deCh0103 = resolveStatusRelease(
    getShowcaseTexts("de-ch").status,
    { tag: "v0.10.3", url: v0103Url },
    releasesUrl,
  );
  assert.equal(deCh0103.tag, "v0.10.3");
  assert.equal(deCh0103.title, "Release v0.10.3");
  assert.equal(deCh0103.summary, getShowcaseTexts("de-ch").status.releases["v0.10.3"]?.summary);
  assert.ok(deCh0103.summary.includes("«Gespeichertes Passwort aktualisieren…»"));
  assert.equal(deCh0103.releaseHighlightsLabel, "Highlights von v0.10.3 (Englisch)");
  assert.equal(deCh0103.releaseHighlightsUrl, v0103Url);
  assert.equal(deCh0103.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(deCh0103.milestones.map((m) => m.id), expected0103Ids);

  const v0102Url = "https://github.com/Swissbite/kestic/releases/tag/v0.10.2";
  const expected0102Ids = [
    "v0.10.2",
    "v0.10.1",
    "v0.10.0",
    "v0.9.2",
    "v0.9.1",
    "v0.9.0",
    "v0.8.0",
    "v0.7.1",
    "M7",
    "M6",
    "M5",
    "M4",
    "M3",
    "M2",
    "M1",
    "M0",
  ];
  const en0102 = resolveStatusRelease(
    getShowcaseTexts("en").status,
    { tag: "v0.10.2", url: v0102Url },
    releasesUrl,
  );
  assert.equal(en0102.tag, "v0.10.2");
  assert.equal(en0102.title, "Release v0.10.2");
  assert.equal(en0102.summary, EN_SHOWCASE.status.releases["v0.10.2"]?.summary);
  assert.equal(en0102.releaseHighlightsLabel, "v0.10.2 release highlights");
  assert.equal(en0102.releaseHighlightsUrl, v0102Url);
  assert.equal(en0102.releaseHistorySummary, "Release history");
  assert.deepEqual(en0102.milestones.map((m) => m.id), expected0102Ids);

  const de0102 = resolveStatusRelease(
    getShowcaseTexts("de").status,
    { tag: "v0.10.2", url: v0102Url },
    releasesUrl,
  );
  assert.equal(de0102.tag, "v0.10.2");
  assert.equal(de0102.title, "Release v0.10.2");
  assert.equal(de0102.summary, DE_SHOWCASE.status.releases["v0.10.2"]?.summary);
  assert.equal(de0102.releaseHighlightsLabel, "Highlights von v0.10.2 (Englisch)");
  assert.equal(de0102.releaseHighlightsUrl, v0102Url);
  assert.equal(de0102.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(de0102.milestones.map((m) => m.id), expected0102Ids);

  const deCh0102 = resolveStatusRelease(
    getShowcaseTexts("de-ch").status,
    { tag: "v0.10.2", url: v0102Url },
    releasesUrl,
  );
  assert.equal(deCh0102.tag, "v0.10.2");
  assert.equal(deCh0102.title, "Release v0.10.2");
  assert.equal(deCh0102.summary, getShowcaseTexts("de-ch").status.releases["v0.10.2"]?.summary);
  assert.equal(deCh0102.releaseHighlightsLabel, "Highlights von v0.10.2 (Englisch)");
  assert.equal(deCh0102.releaseHighlightsUrl, v0102Url);
  assert.equal(deCh0102.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(deCh0102.milestones.map((m) => m.id), expected0102Ids);

  const v0101Url = "https://github.com/Swissbite/kestic/releases/tag/v0.10.1";
  const expected0101Ids = [
    "v0.10.1",
    "v0.10.0",
    "v0.9.2",
    "v0.9.1",
    "v0.9.0",
    "v0.8.0",
    "v0.7.1",
    "M7",
    "M6",
    "M5",
    "M4",
    "M3",
    "M2",
    "M1",
    "M0",
  ];
  const en0101 = resolveStatusRelease(
    getShowcaseTexts("en").status,
    { tag: "v0.10.1", url: v0101Url },
    releasesUrl,
  );
  assert.equal(en0101.tag, "v0.10.1");
  assert.equal(en0101.title, "Release v0.10.1");
  assert.equal(en0101.summary, EN_SHOWCASE.status.releases["v0.10.1"]?.summary);
  assert.equal(en0101.releaseHighlightsLabel, "v0.10.1 release highlights");
  assert.equal(en0101.releaseHighlightsUrl, v0101Url);
  assert.equal(en0101.releaseHistorySummary, "Release history");
  assert.deepEqual(en0101.milestones.map((m) => m.id), expected0101Ids);

  const de0101 = resolveStatusRelease(
    getShowcaseTexts("de").status,
    { tag: "v0.10.1", url: v0101Url },
    releasesUrl,
  );
  assert.equal(de0101.tag, "v0.10.1");
  assert.equal(de0101.title, "Release v0.10.1");
  assert.equal(de0101.summary, DE_SHOWCASE.status.releases["v0.10.1"]?.summary);
  assert.equal(de0101.releaseHighlightsLabel, "Highlights von v0.10.1 (Englisch)");
  assert.equal(de0101.releaseHighlightsUrl, v0101Url);
  assert.equal(de0101.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(de0101.milestones.map((m) => m.id), expected0101Ids);

  const deCh0101 = resolveStatusRelease(
    getShowcaseTexts("de-ch").status,
    { tag: "v0.10.1", url: v0101Url },
    releasesUrl,
  );
  assert.equal(deCh0101.tag, "v0.10.1");
  assert.equal(deCh0101.title, "Release v0.10.1");
  assert.equal(deCh0101.summary, getShowcaseTexts("de-ch").status.releases["v0.10.1"]?.summary);
  assert.equal(deCh0101.releaseHighlightsLabel, "Highlights von v0.10.1 (Englisch)");
  assert.equal(deCh0101.releaseHighlightsUrl, v0101Url);
  assert.equal(deCh0101.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(deCh0101.milestones.map((m) => m.id), expected0101Ids);

  const v0100Url = "https://github.com/Swissbite/kestic/releases/tag/v0.10.0";
  const en0100 = resolveStatusRelease(
    getShowcaseTexts("en").status,
    { tag: "v0.10.0", url: v0100Url },
    releasesUrl,
  );
  assert.equal(en0100.tag, "v0.10.0");
  assert.equal(en0100.title, "Release v0.10.0");
  assert.equal(en0100.summary, EN_SHOWCASE.status.releases["v0.10.0"]?.summary);
  assert.equal(en0100.releaseHighlightsLabel, "v0.10.0 release highlights");
  assert.equal(en0100.releaseHighlightsUrl, v0100Url);
  assert.equal(en0100.releaseHistorySummary, "Release history");
  assert.deepEqual(
    en0100.milestones.map((m) => m.id),
    ["v0.10.0", "v0.9.2", "v0.9.1", "v0.9.0", "v0.8.0", "v0.7.1", "M7", "M6", "M5", "M4", "M3", "M2", "M1", "M0"],
  );

  const de0100 = resolveStatusRelease(
    getShowcaseTexts("de").status,
    { tag: "v0.10.0", url: v0100Url },
    releasesUrl,
  );
  assert.equal(de0100.tag, "v0.10.0");
  assert.equal(de0100.title, "Release v0.10.0");
  assert.equal(de0100.summary, DE_SHOWCASE.status.releases["v0.10.0"]?.summary);
  assert.equal(de0100.releaseHighlightsLabel, "Highlights von v0.10.0 (Englisch)");
  assert.equal(de0100.releaseHighlightsUrl, v0100Url);
  assert.equal(de0100.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(
    de0100.milestones.map((m) => m.id),
    ["v0.10.0", "v0.9.2", "v0.9.1", "v0.9.0", "v0.8.0", "v0.7.1", "M7", "M6", "M5", "M4", "M3", "M2", "M1", "M0"],
  );

  const deCh0100 = resolveStatusRelease(
    getShowcaseTexts("de-ch").status,
    { tag: "v0.10.0", url: v0100Url },
    releasesUrl,
  );
  assert.equal(deCh0100.tag, "v0.10.0");
  assert.equal(deCh0100.title, "Release v0.10.0");
  assert.equal(deCh0100.summary, getShowcaseTexts("de-ch").status.releases["v0.10.0"]?.summary);
  assert.ok(deCh0100.summary.includes("«Sicher entfernen»"));
  assert.equal(deCh0100.releaseHighlightsLabel, "Highlights von v0.10.0 (Englisch)");
  assert.equal(deCh0100.releaseHighlightsUrl, v0100Url);
  assert.equal(deCh0100.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(
    deCh0100.milestones.map((m) => m.id),
    ["v0.10.0", "v0.9.2", "v0.9.1", "v0.9.0", "v0.8.0", "v0.7.1", "M7", "M6", "M5", "M4", "M3", "M2", "M1", "M0"],
  );

  const v092Url = "https://github.com/Swissbite/kestic/releases/tag/v0.9.2";
  const en092 = resolveStatusRelease(
    getShowcaseTexts("en").status,
    { tag: "v0.9.2", url: v092Url },
    releasesUrl,
  );
  assert.equal(en092.tag, "v0.9.2");
  assert.equal(en092.title, "Release v0.9.2");
  assert.equal(en092.summary, EN_SHOWCASE.status.releases["v0.9.2"]?.summary);
  assert.equal(en092.releaseHighlightsLabel, "v0.9.2 release highlights");
  assert.equal(en092.releaseHighlightsUrl, v092Url);
  assert.equal(en092.releaseHistorySummary, "Release history");
  assert.deepEqual(
    en092.milestones.map((m) => m.id),
    ["v0.9.2", "v0.9.1", "v0.9.0", "v0.8.0", "v0.7.1", "M7", "M6", "M5", "M4", "M3", "M2", "M1", "M0"],
  );

  const de092 = resolveStatusRelease(
    getShowcaseTexts("de").status,
    { tag: "v0.9.2", url: v092Url },
    releasesUrl,
  );
  assert.equal(de092.summary, DE_SHOWCASE.status.releases["v0.9.2"]?.summary);
  assert.equal(de092.releaseHighlightsLabel, "Highlights von v0.9.2 (Englisch)");
  assert.equal(de092.releaseHistorySummary, "Release-Verlauf");

  const deCh092 = resolveStatusRelease(
    getShowcaseTexts("de-ch").status,
    { tag: "v0.9.2", url: v092Url },
    releasesUrl,
  );
  assert.equal(deCh092.summary, getShowcaseTexts("de-ch").status.releases["v0.9.2"]?.summary);
  assert.equal(deCh092.releaseHistorySummary, "Release-Verlauf");

  const v091Url = "https://github.com/Swissbite/kestic/releases/tag/v0.9.1";
  const en091 = resolveStatusRelease(
    getShowcaseTexts("en").status,
    { tag: "v0.9.1", url: v091Url },
    releasesUrl,
  );
  assert.equal(en091.tag, "v0.9.1");
  assert.equal(en091.title, "Release v0.9.1");
  assert.equal(en091.summary, EN_SHOWCASE.status.releases["v0.9.1"]?.summary);
  assert.equal(en091.releaseHighlightsLabel, "v0.9.1 release highlights");
  assert.equal(en091.releaseHighlightsUrl, v091Url);
  assert.deepEqual(
    en091.milestones.map((m) => m.id),
    ["v0.9.1", "v0.9.0", "v0.8.0", "v0.7.1", "M7", "M6", "M5", "M4", "M3", "M2", "M1", "M0"],
  );

  const v090Url = "https://github.com/Swissbite/kestic/releases/tag/v0.9.0";
  const en090 = resolveStatusRelease(
    getShowcaseTexts("en").status,
    { tag: "v0.9.0", url: v090Url },
    releasesUrl,
  );
  assert.equal(en090.tag, "v0.9.0");
  assert.equal(en090.title, "Release v0.9.0");
  assert.equal(en090.summary, EN_SHOWCASE.status.releases["v0.9.0"]?.summary);
  assert.equal(en090.releaseHighlightsLabel, "v0.9.0 release highlights");
  assert.equal(en090.releaseHighlightsUrl, v090Url);

  const de090 = resolveStatusRelease(
    getShowcaseTexts("de").status,
    { tag: "v0.9.0", url: v090Url },
    releasesUrl,
  );
  assert.equal(de090.tag, "v0.9.0");
  assert.equal(de090.title, "Release v0.9.0");
  assert.equal(de090.summary, DE_SHOWCASE.status.releases["v0.9.0"]?.summary);
  assert.equal(de090.releaseHighlightsLabel, "Highlights von v0.9.0 (Englisch)");
  assert.equal(de090.releaseHighlightsUrl, v090Url);

  const deCh090 = resolveStatusRelease(
    getShowcaseTexts("de-ch").status,
    { tag: "v0.9.0", url: v090Url },
    releasesUrl,
  );
  assert.equal(deCh090.tag, "v0.9.0");
  assert.equal(deCh090.title, "Release v0.9.0");
  assert.equal(deCh090.summary, getShowcaseTexts("de-ch").status.releases["v0.9.0"]?.summary);
  assert.equal(deCh090.releaseHighlightsLabel, "Highlights von v0.9.0 (Englisch)");
  assert.equal(deCh090.releaseHighlightsUrl, v090Url);

  // Older published release.tag must omit unreleased v0.9.1/v0.9.2 from release history and sort newest first.
  const expected090Ids = ["v0.9.0", "v0.8.0", "v0.7.1", "M7", "M6", "M5", "M4", "M3", "M2", "M1", "M0"];
  assert.equal(en090.releaseHistorySummary, "Release history");
  assert.equal(de090.releaseHistorySummary, "Release-Verlauf");
  assert.equal(deCh090.releaseHistorySummary, "Release-Verlauf");
  assert.deepEqual(en090.milestones.map((m) => m.id), expected090Ids);
  assert.deepEqual(de090.milestones.map((m) => m.id), expected090Ids);
  assert.deepEqual(deCh090.milestones.map((m) => m.id), expected090Ids);

  // Synthetic Swiss German transformation on status.releases converts ß, „…“, and spaced %.
  const syntheticDeCh = deriveSwissGermanShowcase({
    ...DE_SHOWCASE,
    status: {
      ...DE_SHOWCASE.status,
      releases: {
        ...DE_SHOWCASE.status.releases,
        "v0.9.0": { summary: "Größe „Test“ bei 25 % Fortschritt." },
      },
    },
  });
  assert.equal(
    syntheticDeCh.status.releases["v0.9.0"]?.summary,
    "Grösse «Test» bei 25% Fortschritt.",
  );
});

test("resolveStatusRelease falls back cleanly for null, unknown, older, and empty releases", () => {
  const releasesUrl = "https://github.com/Swissbite/kestic/releases";
  const enStatus = getShowcaseTexts("en").status;
  const deStatus = getShowcaseTexts("de").status;
  const newestTag = selectNewestReleaseTag(enStatus.releases);
  assert.equal(newestTag, "v0.10.3");

  const localFallback = resolveStatusRelease(enStatus, null, releasesUrl);
  assert.equal(localFallback.tag, "v0.10.3");
  assert.equal(localFallback.title, "Release v0.10.3");
  assert.equal(localFallback.summary, enStatus.releases["v0.10.3"]?.summary);
  const expected0103Ids = ["v0.10.3", "v0.10.2", "v0.10.1", "v0.10.0", "v0.9.2", "v0.9.1", "v0.9.0", "v0.8.0", "v0.7.1", "M7", "M6", "M5", "M4", "M3", "M2", "M1", "M0"];
  assert.equal(localFallback.releaseHighlightsLabel, enStatus.fallback.releaseHighlights);
  assert.equal(localFallback.releaseHighlightsUrl, releasesUrl);
  assert.equal(localFallback.releaseHistorySummary, "Release history");
  assert.deepEqual(localFallback.milestones.map((m) => m.id), expected0103Ids);

  // Newer unknown release.tag falls back to newest known entry <= release.tag and caps milestones to it.
  const newerUnknownFallback = resolveStatusRelease(
    {
      ...enStatus,
      milestones: [
        ...enStatus.milestones,
        { id: "v0.10.4", name: "Next", scope: "Patch", state: "done" },
      ],
    },
    { tag: "v0.10.4", url: "https://github.com/Swissbite/kestic/releases/tag/v0.10.4" },
    releasesUrl,
  );
  assert.equal(newerUnknownFallback.tag, "v0.10.3");
  assert.equal(newerUnknownFallback.title, "Release v0.10.3");
  assert.equal(newerUnknownFallback.summary, enStatus.releases["v0.10.3"]?.summary);
  assert.equal(newerUnknownFallback.releaseHighlightsLabel, enStatus.fallback.releaseHighlights);
  assert.equal(newerUnknownFallback.releaseHighlightsUrl, releasesUrl);
  assert.equal(newerUnknownFallback.releaseHistorySummary, "Release history");
  assert.deepEqual(newerUnknownFallback.milestones.map((m) => m.id), expected0103Ids);

  // Older unknown release.tag (e.g. v0.8.0) must not leak v0.9.0/v0.9.1/v0.9.2 or non-semver pre-release milestones.
  const v080Url = "https://github.com/Swissbite/kestic/releases/tag/v0.8.0";
  const olderUnknown = resolveStatusRelease(
    {
      ...enStatus,
      milestones: [
        ...enStatus.milestones,
        { id: "v0.9.3-rc.1", name: "RC", scope: "Pre", state: "done" },
      ],
    },
    { tag: "v0.8.0", url: v080Url },
    releasesUrl,
  );
  assert.equal(olderUnknown.tag, "v0.8.0");
  assert.equal(olderUnknown.title, "Release v0.8.0");
  assert.equal(olderUnknown.summary, enStatus.fallback.summary);
  assert.equal(olderUnknown.releaseHighlightsLabel, "v0.8.0 release highlights");
  assert.equal(olderUnknown.releaseHighlightsUrl, v080Url);
  assert.ok(
    !olderUnknown.milestones.some(
      (m) =>
        m.id === "v0.9.0" ||
        m.id === "v0.9.1" ||
        m.id === "v0.9.2" ||
        m.id === "v0.9.3-rc.1" ||
        m.id === "v0.10.0" ||
        m.id === "v0.10.1" ||
        m.id === "v0.10.2" ||
        m.id === "v0.10.3",
    ),
  );

  // Non-semver keys in status.releases and non-semver maxTag / release.tag fail closed.
  assert.equal(
    selectNewestReleaseTag({ "0.9.2": { summary: "x" }, "v0.10.0-rc.1": { summary: "y" } }),
    null,
  );
  assert.equal(
    selectNewestReleaseTag({
      "0.9.2": { summary: "x" },
      "v0.10.0-rc.1": { summary: "y" },
      "v0.9.0": { summary: "ok" },
    }),
    "v0.9.0",
  );
  assert.equal(
    selectNewestReleaseTag(
      {
        "0.9.2": { summary: "future" },
        "v0.10.0-rc.1": { summary: "rc" },
        "v0.9.0": { summary: "ok" },
      },
      "v0.8.0",
    ),
    null,
  );
  assert.equal(selectNewestReleaseTag(enStatus.releases, "v0.8.0-rc.1"), null);
  assert.equal(selectNewestReleaseTag(enStatus.releases, ""), null);

  const nonSemverRelease = resolveStatusRelease(
    { ...enStatus, releases: { "v0.10.0-rc.1": { summary: "RC" } } },
    { tag: "v0.10.0-rc.1", url: "https://example.com/rc" },
    releasesUrl,
  );
  assert.equal(nonSemverRelease.tag, null);
  assert.equal(nonSemverRelease.summary, enStatus.fallback.summary);
  assert.equal(nonSemverRelease.releaseHighlightsUrl, releasesUrl);

  // Empty releases map falls back cleanly and filters out unreleased semver/non-semver milestones.
  const emptyWithUnreleased = resolveStatusRelease(
    {
      ...enStatus,
      releases: {},
      milestones: [
        ...enStatus.milestones,
        { id: "v0.9.3", name: "Next", scope: "Patch", state: "done" },
        { id: "v0.9.3-rc.1", name: "RC", scope: "Pre", state: "done" },
      ],
    },
    null,
    releasesUrl,
  );
  assert.ok(
    !emptyWithUnreleased.milestones.some(
      (m) =>
        m.id === "v0.9.2" ||
        m.id === "v0.9.3" ||
        m.id === "v0.9.3-rc.1" ||
        m.id === "v0.10.0" ||
        m.id === "v0.10.1" ||
        m.id === "v0.10.2" ||
        m.id === "v0.10.3",
    ),
  );

  // Empty or all-filtered-out milestones yield empty list and empty summary string.
  const emptyMilestones = resolveStatusRelease(
    { ...enStatus, milestones: [] },
    { tag: "v0.9.1", url: "https://github.com/Swissbite/kestic/releases/tag/v0.9.1" },
    releasesUrl,
  );
  assert.deepEqual(emptyMilestones.milestones, []);
  assert.equal(emptyMilestones.releaseHistorySummary, "");

  const filteredEmptyMilestones = resolveStatusRelease(
    { ...enStatus, milestones: [{ id: "v0.9.1", name: "X", scope: "Y", state: "done" }] },
    { tag: "v0.8.0", url: v080Url },
    releasesUrl,
  );
  assert.deepEqual(filteredEmptyMilestones.milestones, []);
  assert.equal(filteredEmptyMilestones.releaseHistorySummary, "");

  // Semver ordering picks newest regardless of object key order.
  assert.equal(
    selectNewestReleaseTag({
      "v0.9.0": { summary: "nine-zero" },
      "v0.9.1": { summary: "nine-one" },
      "v0.10.0": { summary: "ten" },
    }),
    "v0.10.0",
  );
  assert.equal(
    selectNewestReleaseTag({
      "v0.9.1": { summary: "nine-one" },
      "v0.9.10": { summary: "nine-ten" },
    }),
    "v0.9.10",
  );

  // Empty releases map falls back cleanly to localized fallback strings and validates templates.
  const emptyEn = resolveStatusRelease({ ...enStatus, releases: {} }, null, releasesUrl);
  assert.equal(emptyEn.tag, null);
  assert.equal(emptyEn.title, enStatus.fallback.title);
  assert.equal(emptyEn.summary, enStatus.fallback.summary);
  assert.equal(emptyEn.releaseHighlightsLabel, enStatus.fallback.releaseHighlights);
  assert.equal(emptyEn.releaseHighlightsUrl, releasesUrl);

  const emptyDe = resolveStatusRelease({ ...deStatus, releases: {} }, null, releasesUrl);
  assert.equal(emptyDe.tag, null);
  assert.equal(emptyDe.title, deStatus.fallback.title);
  assert.equal(emptyDe.summary, deStatus.fallback.summary);
  assert.equal(emptyDe.releaseHighlightsLabel, deStatus.fallback.releaseHighlights);
  assert.equal(emptyDe.releaseHighlightsUrl, releasesUrl);

  const emptyWithRelease = resolveStatusRelease(
    { ...enStatus, releases: {} },
    { tag: "v0.9.0", url: "https://github.com/Swissbite/kestic/releases/tag/v0.9.0" },
    releasesUrl,
  );
  assert.equal(emptyWithRelease.tag, "v0.9.0");
  assert.equal(emptyWithRelease.title, "Release v0.9.0");
  assert.equal(emptyWithRelease.summary, enStatus.fallback.summary);
  assert.equal(emptyWithRelease.releaseHighlightsUrl, "https://github.com/Swissbite/kestic/releases/tag/v0.9.0");

  assert.throws(
    () => resolveStatusRelease({ ...enStatus, releases: {}, title: "Release {unknown}" }, null, releasesUrl),
    /Unknown template placeholder/,
  );

  // Unsorted milestones with multi-digit M-IDs and semver tags are sorted newest-first.
  const scrambledMilestones = [
    { id: "M2", name: "M2", scope: "s", state: "done" },
    { id: "v0.7.1", name: "v0.7.1", scope: "s", state: "done" },
    { id: "M10", name: "M10", scope: "s", state: "done" },
    { id: "v0.10.0", name: "v0.10.0", scope: "s", state: "done" },
    { id: "M0", name: "M0", scope: "s", state: "done" },
    { id: "v0.9.2", name: "v0.9.2", scope: "s", state: "done" },
  ];
  const sortedWithTag = resolveStatusRelease(
    {
      ...enStatus,
      releases: { "v0.10.0": { summary: "Ten" } },
      milestones: scrambledMilestones,
    },
    { tag: "v0.10.0", url: "https://github.com/Swissbite/kestic/releases/tag/v0.10.0" },
    releasesUrl,
  );
  assert.deepEqual(
    sortedWithTag.milestones.map((m) => m.id),
    ["v0.10.0", "v0.9.2", "v0.7.1", "M10", "M2", "M0"],
  );
  const sortedEmptyReleases = resolveStatusRelease(
    { ...enStatus, releases: {}, milestones: scrambledMilestones },
    null,
    releasesUrl,
  );
  assert.deepEqual(
    sortedEmptyReleases.milestones.map((m) => m.id),
    ["M10", "M2", "M0"],
  );
});

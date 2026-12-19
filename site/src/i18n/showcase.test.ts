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
    "status.plannedAfter": ["tag"],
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
  assert.deepEqual(deTags, enTags);
  assert.deepEqual(deChTags, enTags);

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
  assert.equal(en090.plannedAfterLabel, "Planned after v0.9.0 (German)");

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
  assert.equal(de090.plannedAfterLabel, "Geplant nach v0.9.0 (Deutsch)");

  const deCh090 = resolveStatusRelease(
    getShowcaseTexts("de-ch").status,
    { tag: "v0.9.0", url: v090Url },
    releasesUrl,
  );
  assert.equal(deCh090.tag, "v0.9.0");
  assert.equal(deCh090.summary, getShowcaseTexts("de-ch").status.releases["v0.9.0"]?.summary);
  assert.ok(!deCh090.summary.includes("ß"));
});

test("resolveStatusRelease falls back to newest entry and GitHub Releases when release is null or unknown", () => {
  const releasesUrl = "https://github.com/Swissbite/kestic/releases";
  const enStatus = getShowcaseTexts("en").status;
  const newestTag = selectNewestReleaseTag(enStatus.releases);
  assert.equal(newestTag, "v0.9.1");

  const localFallback = resolveStatusRelease(enStatus, null, releasesUrl);
  assert.equal(localFallback.tag, "v0.9.1");
  assert.equal(localFallback.title, "Release v0.9.1");
  assert.equal(localFallback.summary, enStatus.releases["v0.9.1"]?.summary);
  assert.equal(localFallback.releaseHighlightsLabel, "v0.9.1 release highlights");
  assert.equal(localFallback.releaseHighlightsUrl, releasesUrl);

  const unknownTagFallback = resolveStatusRelease(
    enStatus,
    { tag: "v0.9.99", url: "https://github.com/Swissbite/kestic/releases/tag/v0.9.99" },
    releasesUrl,
  );
  assert.equal(unknownTagFallback.tag, "v0.9.1");
  assert.equal(unknownTagFallback.title, "Release v0.9.1");
  assert.equal(unknownTagFallback.summary, enStatus.releases["v0.9.1"]?.summary);
  assert.equal(unknownTagFallback.releaseHighlightsUrl, releasesUrl);

  // Semver ordering picks v0.10.0 over v0.9.1 regardless of object key order.
  assert.equal(
    selectNewestReleaseTag({
      "v0.10.0": { summary: "ten" },
      "v0.9.1": { summary: "nine-one" },
      "v0.9.0": { summary: "nine-zero" },
    }),
    "v0.10.0",
  );

  // Empty releases map falls back cleanly to GitHub Releases.
  const emptyFallback = resolveStatusRelease(
    { ...enStatus, releases: {} },
    null,
    releasesUrl,
  );
  assert.equal(emptyFallback.tag, null);
  assert.equal(emptyFallback.releaseHighlightsUrl, releasesUrl);
});

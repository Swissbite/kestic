// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import type { Release } from "../build-info.ts";
import { transformSwissGermanStrings, type SiteLocale } from "./de-ch.ts";
import { DE_SHOWCASE } from "./de.ts";
import { EN_SHOWCASE } from "./en.ts";
import { parseTemplate } from "./template.ts";
import type { ShowcaseTexts } from "./types.ts";

// Genuine Swiss German overrides that differ beyond mechanical `ß -> ss`, `„…“` -> `«…»`, `%1%`.
const DE_CH_OVERRIDES: Partial<ShowcaseTexts> = {
  htmlLang: "de-CH",
  ogLocale: "de_CH",
};

export function deriveSwissGermanShowcase(
  de: ShowcaseTexts,
  overrides: Partial<ShowcaseTexts> = DE_CH_OVERRIDES,
): ShowcaseTexts {
  const converted = transformSwissGermanStrings(de);
  return {
    ...converted,
    ...overrides,
  };
}

const DE_CH_SHOWCASE: ShowcaseTexts = deriveSwissGermanShowcase(DE_SHOWCASE);

export function getShowcaseTexts(locale: SiteLocale): ShowcaseTexts {
  switch (locale) {
    case "en":
      return EN_SHOWCASE;
    case "de":
      return DE_SHOWCASE;
    case "de-ch":
      return DE_CH_SHOWCASE;
  }
}

export interface ResolvedStatusRelease {
  readonly tag: string | null;
  readonly title: string;
  readonly summary: string;
  readonly releaseHighlightsLabel: string;
  readonly releaseHighlightsUrl: string;
  readonly plannedAfterLabel: string;
}

function formatTagTemplate(template: string, tag: string): string {
  return parseTemplate(template, ["tag"])
    .map((part) => (part.kind === "text" ? part.value : tag))
    .join("");
}

function parseSemverTag(tag: string): readonly [number, number, number] | null {
  const match = /^v([0-9]+)\.([0-9]+)\.([0-9]+)$/.exec(tag);
  if (match === null) {
    return null;
  }
  return [Number(match[1]), Number(match[2]), Number(match[3])];
}

function compareSemverTagsDesc(a: string, b: string): number {
  const pa = parseSemverTag(a);
  const pb = parseSemverTag(b);
  if (pa !== null && pb !== null) {
    if (pb[0] !== pa[0]) return pb[0] - pa[0];
    if (pb[1] !== pa[1]) return pb[1] - pa[1];
    return pb[2] - pa[2];
  }
  if (pa !== null) return -1;
  if (pb !== null) return 1;
  return b.localeCompare(a);
}

export function selectNewestReleaseTag(
  releases: ShowcaseTexts["status"]["releases"],
): string | null {
  const tags = Object.keys(releases);
  if (tags.length === 0) {
    return null;
  }
  tags.sort(compareSemverTagsDesc);
  return tags[0] ?? null;
}

export function resolveStatusRelease(
  status: ShowcaseTexts["status"],
  release: Pick<Release, "tag" | "url"> | null,
  releasesUrl: string,
): ResolvedStatusRelease {
  if (release !== null && Object.hasOwn(status.releases, release.tag)) {
    const entry = status.releases[release.tag]!;
    return {
      tag: release.tag,
      title: formatTagTemplate(status.title, release.tag),
      summary: entry.summary,
      releaseHighlightsLabel: formatTagTemplate(status.releaseHighlights, release.tag),
      releaseHighlightsUrl: release.url,
      plannedAfterLabel: formatTagTemplate(status.plannedAfter, release.tag),
    };
  }

  const newestTag = selectNewestReleaseTag(status.releases);
  if (newestTag !== null) {
    const entry = status.releases[newestTag]!;
    return {
      tag: newestTag,
      title: formatTagTemplate(status.title, newestTag),
      summary: entry.summary,
      releaseHighlightsLabel: formatTagTemplate(status.releaseHighlights, newestTag),
      releaseHighlightsUrl: releasesUrl,
      plannedAfterLabel: formatTagTemplate(status.plannedAfter, newestTag),
    };
  }

  return {
    tag: null,
    title: status.title.replace(/\s*\{tag\}/g, "").trim() || "Releases",
    summary: "",
    releaseHighlightsLabel: status.releaseHighlights.replace(/\{tag\}\s*/g, "").trim() || "Releases",
    releaseHighlightsUrl: releasesUrl,
    plannedAfterLabel: status.plannedAfter.replace(/\s*\{tag\}/g, "").trim(),
  };
}

export function localeHomeHref(base: string, locale: SiteLocale): string {
  const cleanBase = base.replace(/\/$/, "");
  return locale === "en" ? `${cleanBase}/` : `${cleanBase}/${locale}/`;
}

export function localeDocsHref(base: string, locale: SiteLocale): string {
  const cleanBase = base.replace(/\/$/, "");
  return locale === "en" ? `${cleanBase}/docs/` : `${cleanBase}/${locale}/docs/`;
}

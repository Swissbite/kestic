// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import type { Release } from "../build-info.ts";
import { transformSwissGermanStrings, type SiteLocale } from "./de-ch.ts";
import { DE_SHOWCASE } from "./de.ts";
import { EN_SHOWCASE } from "./en.ts";
import { parseTemplate } from "./template.ts";
import type { LocalizedMilestone, ShowcaseTexts } from "./types.ts";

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
  readonly milestoneHistorySummary: string;
  readonly milestones: readonly LocalizedMilestone[];
}

function formatSinglePlaceholder(template: string, key: string, value: string): string {
  return parseTemplate(template, [key])
    .map((part) => (part.kind === "text" ? part.value : value))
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
  maxTag?: string,
): string | null {
  if (maxTag !== undefined && parseSemverTag(maxTag) === null) {
    return null;
  }
  const tags = Object.keys(releases).filter((tag) => {
    if (parseSemverTag(tag) === null) {
      return false;
    }
    if (maxTag === undefined) {
      return true;
    }
    return compareSemverTagsDesc(tag, maxTag) >= 0;
  });
  if (tags.length === 0) {
    return null;
  }
  tags.sort(compareSemverTagsDesc);
  return tags[0] ?? null;
}

function filterMilestonesForTag(
  milestones: readonly LocalizedMilestone[],
  activeTag: string | null,
): readonly LocalizedMilestone[] {
  const activeParsed = activeTag === null ? null : parseSemverTag(activeTag);
  return milestones.filter((m) => {
    if (parseSemverTag(m.id) === null) {
      return /^M[0-9]+$/.test(m.id);
    }
    if (activeTag === null || activeParsed === null) {
      return false;
    }
    return compareSemverTagsDesc(m.id, activeTag) >= 0;
  });
}

function formatMilestoneIds(milestones: readonly LocalizedMilestone[]): string {
  const parts: string[] = [];
  let i = 0;
  while (i < milestones.length) {
    const id = milestones[i]!.id;
    const mMatch = /^M([0-9]+)$/.exec(id);
    if (mMatch !== null) {
      let end = i;
      let num = Number(mMatch[1]);
      while (end + 1 < milestones.length) {
        const nextMatch = /^M([0-9]+)$/.exec(milestones[end + 1]!.id);
        if (nextMatch !== null && Number(nextMatch[1]) === num + 1) {
          end += 1;
          num += 1;
        } else {
          break;
        }
      }
      if (end > i) {
        parts.push(`${milestones[i]!.id}–${milestones[end]!.id}`);
        i = end + 1;
        continue;
      }
    }
    parts.push(id);
    i += 1;
  }
  return parts.join(", ");
}

export function resolveStatusRelease(
  status: ShowcaseTexts["status"],
  release: Pick<Release, "tag" | "url"> | null,
  releasesUrl: string,
): ResolvedStatusRelease {
  // Validate templates upfront regardless of whether `releases` has entries.
  parseTemplate(status.title, ["tag"]);
  parseTemplate(status.releaseHighlights, ["tag"]);
  parseTemplate(status.plannedAfter, ["tag"]);
  parseTemplate(status.milestoneHistorySummary, ["ids"]);

  const newestForRelease =
    release !== null ? selectNewestReleaseTag(status.releases, release.tag) : selectNewestReleaseTag(status.releases);

  const buildMilestoneSummary = (capTag: string | null) => {
    const filteredMilestones = filterMilestonesForTag(status.milestones, capTag);
    const milestoneHistorySummary =
      filteredMilestones.length === 0
        ? ""
        : formatSinglePlaceholder(
            status.milestoneHistorySummary,
            "ids",
            formatMilestoneIds(filteredMilestones),
          );
    return { filteredMilestones, milestoneHistorySummary };
  };

  if (
    release !== null &&
    parseSemverTag(release.tag) !== null &&
    Object.hasOwn(status.releases, release.tag)
  ) {
    const entry = status.releases[release.tag]!;
    const { filteredMilestones, milestoneHistorySummary } = buildMilestoneSummary(release.tag);
    return {
      tag: release.tag,
      title: formatSinglePlaceholder(status.title, "tag", release.tag),
      summary: entry.summary,
      releaseHighlightsLabel: formatSinglePlaceholder(status.releaseHighlights, "tag", release.tag),
      releaseHighlightsUrl: release.url,
      plannedAfterLabel: formatSinglePlaceholder(status.plannedAfter, "tag", release.tag),
      milestoneHistorySummary,
      milestones: filteredMilestones,
    };
  }

  if (newestForRelease !== null) {
    const entry = status.releases[newestForRelease]!;
    const { filteredMilestones, milestoneHistorySummary } = buildMilestoneSummary(newestForRelease);
    return {
      tag: newestForRelease,
      title: formatSinglePlaceholder(status.title, "tag", newestForRelease),
      summary: entry.summary,
      releaseHighlightsLabel: status.fallback.releaseHighlights,
      releaseHighlightsUrl: releasesUrl,
      plannedAfterLabel:
        release !== null
          ? status.fallback.plannedAfter
          : formatSinglePlaceholder(status.plannedAfter, "tag", newestForRelease),
      milestoneHistorySummary,
      milestones: filteredMilestones,
    };
  }

  if (release !== null && parseSemverTag(release.tag) !== null) {
    const { filteredMilestones, milestoneHistorySummary } = buildMilestoneSummary(release.tag);
    return {
      tag: release.tag,
      title: formatSinglePlaceholder(status.title, "tag", release.tag),
      summary: status.fallback.summary,
      releaseHighlightsLabel: formatSinglePlaceholder(status.releaseHighlights, "tag", release.tag),
      releaseHighlightsUrl: release.url,
      plannedAfterLabel: formatSinglePlaceholder(status.plannedAfter, "tag", release.tag),
      milestoneHistorySummary,
      milestones: filteredMilestones,
    };
  }

  const { filteredMilestones, milestoneHistorySummary } = buildMilestoneSummary(null);
  return {
    tag: null,
    title: status.fallback.title,
    summary: status.fallback.summary,
    releaseHighlightsLabel: status.fallback.releaseHighlights,
    releaseHighlightsUrl: releasesUrl,
    plannedAfterLabel: status.fallback.plannedAfter,
    milestoneHistorySummary,
    milestones: filteredMilestones,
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

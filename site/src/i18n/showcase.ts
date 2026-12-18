// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import { transformSwissGermanStrings, type SiteLocale } from "./de-ch.ts";
import { DE_SHOWCASE } from "./de.ts";
import { EN_SHOWCASE } from "./en.ts";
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

export function localeHomeHref(base: string, locale: SiteLocale): string {
  const cleanBase = base.replace(/\/$/, "");
  return locale === "en" ? `${cleanBase}/` : `${cleanBase}/${locale}/`;
}

export function localeDocsHref(base: string, locale: SiteLocale): string {
  const cleanBase = base.replace(/\/$/, "");
  return locale === "en" ? `${cleanBase}/docs/` : `${cleanBase}/${locale}/docs/`;
}

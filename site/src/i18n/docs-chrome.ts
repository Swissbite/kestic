// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import { toSwissGermanText, type SiteLocale } from "./de-ch.ts";

export interface DocsChromeTexts {
  readonly htmlLang: string;
  readonly handbookTitle: string;
  readonly handbookShort: string;
  readonly skipToContent: string;
  readonly languageLabel: string;
  readonly sidebarLabel: string;
  readonly tocLabel: string;
  readonly sections: {
    readonly overview: string;
    readonly explanation: string;
    readonly guides: string;
    readonly troubleshooting: string;
    readonly referenceFaq: string;
  };
  readonly theme: {
    readonly prefix: string;
    readonly auto: string;
    readonly light: string;
    readonly dark: string;
    readonly toLight: string;
    readonly toDark: string;
    readonly toSystem: string;
  };
  readonly footer: {
    readonly handbook: string;
    readonly licensedUnder: string;
    readonly onGithub: string;
    readonly reportIssue: string;
  };
  readonly ogImageAlt: string;
}

const EN_CHROME: DocsChromeTexts = {
  htmlLang: "en",
  handbookTitle: "Kestic Handbook",
  handbookShort: "Handbook",
  skipToContent: "Skip to content",
  languageLabel: "Language",
  sidebarLabel: "Handbook navigation",
  tocLabel: "On this page",
  sections: {
    overview: "Overview",
    explanation: "Explanation",
    guides: "How-to guides",
    troubleshooting: "Troubleshooting",
    referenceFaq: "Reference & FAQ",
  },
  theme: {
    prefix: "Theme",
    auto: "auto",
    light: "light",
    dark: "dark",
    toLight: "Switch to light theme",
    toDark: "Switch to dark theme",
    toSystem: "Switch to system theme",
  },
  footer: {
    handbook: "Kestic Handbook",
    licensedUnder: "Licensed under",
    onGithub: "Kestic on GitHub",
    reportIssue: "Report an issue",
  },
  ogImageAlt:
    "The Kestic logo, a bird over stacked layers, next to the words: kestic. A KDE Plasma desktop app for easy backups with restic.",
};

const DE_CHROME: DocsChromeTexts = {
  htmlLang: "de",
  handbookTitle: "Kestic-Handbuch",
  handbookShort: "Handbuch",
  skipToContent: "Zum Inhalt springen",
  languageLabel: "Sprache",
  sidebarLabel: "Handbuch-Navigation",
  tocLabel: "Auf dieser Seite",
  sections: {
    overview: "Übersicht",
    explanation: "Erklärung",
    guides: "Anleitungen",
    troubleshooting: "Fehlerbehebung",
    referenceFaq: "Referenz & FAQ",
  },
  theme: {
    prefix: "Design",
    auto: "Auto",
    light: "Hell",
    dark: "Dunkel",
    toLight: "Zu hellem Design wechseln",
    toDark: "Zu dunklem Design wechseln",
    toSystem: "Zu Systemdesign wechseln",
  },
  footer: {
    handbook: "Kestic-Handbuch",
    licensedUnder: "Lizenziert unter",
    onGithub: "Kestic auf GitHub",
    reportIssue: "Fehler melden",
  },
  ogImageAlt:
    "Das Kestic-Logo, ein Vogel über gestapelten Ebenen, neben dem Schriftzug: kestic. Eine KDE-Plasma-Desktop-App für einfache Backups mit restic.",
};

function deriveDeChChrome(de: DocsChromeTexts): DocsChromeTexts {
  return {
    htmlLang: "de-CH",
    handbookTitle: toSwissGermanText(de.handbookTitle),
    handbookShort: toSwissGermanText(de.handbookShort),
    skipToContent: toSwissGermanText(de.skipToContent),
    languageLabel: toSwissGermanText(de.languageLabel),
    sidebarLabel: toSwissGermanText(de.sidebarLabel),
    tocLabel: toSwissGermanText(de.tocLabel),
    sections: {
      overview: toSwissGermanText(de.sections.overview),
      explanation: toSwissGermanText(de.sections.explanation),
      guides: toSwissGermanText(de.sections.guides),
      troubleshooting: toSwissGermanText(de.sections.troubleshooting),
      referenceFaq: toSwissGermanText(de.sections.referenceFaq),
    },
    theme: {
      prefix: toSwissGermanText(de.theme.prefix),
      auto: toSwissGermanText(de.theme.auto),
      light: toSwissGermanText(de.theme.light),
      dark: toSwissGermanText(de.theme.dark),
      toLight: toSwissGermanText(de.theme.toLight),
      toDark: toSwissGermanText(de.theme.toDark),
      toSystem: toSwissGermanText(de.theme.toSystem),
    },
    footer: {
      handbook: toSwissGermanText(de.footer.handbook),
      licensedUnder: toSwissGermanText(de.footer.licensedUnder),
      onGithub: toSwissGermanText(de.footer.onGithub),
      reportIssue: toSwissGermanText(de.footer.reportIssue),
    },
    ogImageAlt: toSwissGermanText(de.ogImageAlt),
  };
}

const DE_CH_CHROME = deriveDeChChrome(DE_CHROME);

export function isGermanDocId(rawId: string): boolean {
  return rawId === "de" || rawId.startsWith("de/");
}

export function docSlugFromId(rawId: string): string {
  if (rawId === "de") {
    return "";
  }
  const withoutLocale = rawId.startsWith("de/") ? rawId.slice(3) : rawId;
  const id = withoutLocale.replace(/\.md$/, "");
  if (id === "index") {
    return "";
  }
  return id.replace(/\/index$/, "");
}

export function getDocsChrome(locale: SiteLocale): DocsChromeTexts {
  switch (locale) {
    case "en":
      return EN_CHROME;
    case "de":
      return DE_CHROME;
    case "de-ch":
      return DE_CH_CHROME;
  }
}

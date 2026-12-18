// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import { transformSwissGermanStrings, type SiteLocale } from "./de-ch.ts";
import { DE_SHARED_CHROME, EN_SHARED_CHROME } from "./shared-chrome.ts";
import type { SharedChromeTexts } from "./types.ts";

export interface DocsChromeTexts extends SharedChromeTexts {
  readonly handbookTitle: string;
  readonly handbookShort: string;
  readonly sidebarLabel: string;
  readonly tocLabel: string;
  readonly sections: {
    readonly overview: string;
    readonly explanation: string;
    readonly guides: string;
    readonly troubleshooting: string;
    readonly referenceFaq: string;
  };
  readonly footer: {
    readonly handbook: string;
    readonly licensedUnder: string;
    readonly onGithub: string;
    readonly reportIssue: string;
  };
}

const EN_CHROME: DocsChromeTexts = {
  ...EN_SHARED_CHROME,
  handbookTitle: "Kestic Handbook",
  handbookShort: "Handbook",
  sidebarLabel: "Handbook navigation",
  tocLabel: "On this page",
  sections: {
    overview: "Overview",
    explanation: "Explanation",
    guides: "How-to guides",
    troubleshooting: "Troubleshooting",
    referenceFaq: "Reference & FAQ",
  },
  footer: {
    handbook: "Kestic Handbook",
    licensedUnder: "Licensed under",
    onGithub: "Kestic on GitHub",
    reportIssue: "Report an issue",
  },
};

const DE_CHROME: DocsChromeTexts = {
  ...DE_SHARED_CHROME,
  handbookTitle: "Kestic-Handbuch",
  handbookShort: "Handbuch",
  sidebarLabel: "Handbuch-Navigation",
  tocLabel: "Auf dieser Seite",
  sections: {
    overview: "Übersicht",
    explanation: "Erklärung",
    guides: "Anleitungen",
    troubleshooting: "Fehlerbehebung",
    referenceFaq: "Referenz & FAQ",
  },
  footer: {
    handbook: "Kestic-Handbuch",
    licensedUnder: "Lizenziert unter",
    onGithub: "Kestic auf GitHub",
    reportIssue: "Fehler melden",
  },
};

function deriveDeChChrome(de: DocsChromeTexts): DocsChromeTexts {
  return {
    ...transformSwissGermanStrings(de),
    htmlLang: "de-CH",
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

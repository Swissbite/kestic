// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Typed dictionary schema for the showcase page and its localized UI components.
// Every field is required so a missing translation key fails `astro check`.

export type ScreenshotId =
  | "hero"
  | "setup"
  | "automate"
  | "restore"
  | "destinations"
  | "command";

export interface LocalizedScreenshotText {
  readonly caption: string;
  readonly alt: string;
}

export interface LocalizedFeature {
  readonly term: string;
  readonly text: string;
}

export interface LocalizedChapterDetails {
  readonly summary: string;
  readonly items: readonly LocalizedFeature[];
}

export interface LocalizedChapter {
  readonly id: "setup" | "automate" | "restore" | "destinations";
  readonly short: string;
  readonly title: string;
  readonly lede: string;
  readonly essentials: readonly LocalizedFeature[];
  readonly details: LocalizedChapterDetails;
  readonly shotId: ScreenshotId;
  readonly reverse?: boolean;
}

export interface LocalizedTrustCard {
  readonly title: string;
  readonly text: string;
  readonly label: string;
  readonly href: string;
}

export interface LocalizedMilestone {
  readonly id: string;
  readonly name: string;
  readonly scope: string;
  readonly state: string;
}

export interface LocalizedReleaseStatus {
  readonly summary: string;
}

export interface ThemeToggleTexts {
  readonly prefix: string;
  readonly auto: string;
  readonly light: string;
  readonly dark: string;
  readonly toLight: string;
  readonly toDark: string;
  readonly toSystem: string;
}

export interface LightboxTexts {
  readonly close: string;
  readonly previous: string;
  readonly next: string;
  readonly fullSize: string;
}

export interface SharedChromeTexts {
  readonly htmlLang: string;
  readonly skipToContent: string;
  readonly languageLabel: string;
  readonly theme: ThemeToggleTexts;
  readonly ogImageAlt: string;
}

export interface ShowcaseTexts extends SharedChromeTexts {
  readonly ogLocale: string;
  readonly pageTitle: string;
  readonly pageDescription: string;
  readonly externalLinkSuffix: string;
  readonly pageNavLabel: string;
  readonly windowFrame: {
    readonly enlargeLabel: string;
    readonly enlargeAriaPrefix: string;
  };
  readonly lightbox: LightboxTexts;
  readonly header: {
    readonly homeAriaLabel: string;
    readonly navAriaLabel: string;
    readonly features: string;
    readonly plainRestic: string;
    readonly install: string;
    readonly handbook: string;
    readonly github: string;
  };
  readonly nav: {
    readonly intro: string;
    readonly features: string;
    readonly how: string;
    readonly trust: string;
    readonly install: string;
    readonly status: string;
  };
  readonly hero: {
    readonly eyebrow: string;
    readonly title: string;
    readonly lede: string;
    readonly downloadRelease: string;
    readonly installButton: string;
    readonly handbookButton: string;
    readonly sourceButton: string;
  };
  readonly features: {
    readonly title: string;
    readonly subtitle: string;
    readonly chapters: readonly LocalizedChapter[];
  };
  readonly how: {
    readonly title: string;
    readonly subtitle: string;
    readonly showCommand: string;
    readonly copyShellEnvironment: string;
    readonly commandAriaLabel: string;
    readonly commandComment: string;
    readonly note: string;
    readonly powerPoints: readonly LocalizedFeature[];
    readonly architectureSummary: string;
    readonly architectureAriaLabel: string;
    readonly flowSteps: readonly {
      readonly badge: string;
      readonly title: string;
      readonly description: string;
    }[];
  };
  readonly trust: {
    readonly title: string;
    readonly subtitle: string;
    readonly cards: readonly LocalizedTrustCard[];
  };
  readonly install: {
    readonly title: string;
    readonly releaseLead: string;
    readonly fallbackLead: string;
    readonly fallbackLeadLink: string;
    readonly requirements: {
      readonly systemLabel: string;
      readonly systemValue: string;
      readonly desktopLabel: string;
      readonly desktopValue: string;
      readonly resticLabel: string;
      readonly resticValue: string;
    };
    readonly downloadCommandsAriaLabel: string;
    readonly buildCommandsAriaLabel: string;
    readonly discoverNote: string;
    readonly buildGuide: string;
    readonly handbook: string;
    readonly aptHeading: string;
    readonly aptBody: string;
  };
  readonly status: {
    readonly title: string;
    readonly releaseHighlights: string;
    readonly onlineHandbook: string;
    readonly plannedAfter: string;
    readonly milestoneHistorySummary: string;
    readonly fallback: {
      readonly title: string;
      readonly summary: string;
      readonly releaseHighlights: string;
      readonly plannedAfter: string;
    };
    readonly releases: Readonly<Record<string, LocalizedReleaseStatus>>;
    readonly milestones: readonly LocalizedMilestone[];
  };
  readonly footer: {
    readonly licensePrefix: string;
    readonly handbook: string;
    readonly sourceOnGithub: string;
    readonly builtFromPrefix: string;
    readonly screenshotsNote: string;
    readonly disclaimer: string;
  };
  readonly screenshots: Readonly<Record<ScreenshotId, LocalizedScreenshotText>>;
}

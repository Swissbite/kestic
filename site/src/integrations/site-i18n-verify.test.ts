// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { verifyOnlineSiteOutput } from "./site-i18n-verify.ts";

function validPageHtml(opts: {
  htmlLang: string;
  handbookHref: string;
  redirectScript: boolean;
  componentText: string;
  milestonesHref?: string;
  milestonesLabel?: string;
  extraAttr?: string;
  prePaintInHead?: boolean;
  prePaintInBody?: boolean;
  buttonHidden?: boolean;
  cssText?: string;
}): string {
  const defaultMilestonesLabel = opts.htmlLang === "en" ? "Open milestones" : "Offene Meilensteine (Englisch)";
  const milestonesHref = opts.milestonesHref ?? "https://github.com/Swissbite/kestic/milestones";
  const milestonesLabel = opts.milestonesLabel ?? defaultMilestonesLabel;
  const redirect = opts.redirectScript
    ? "<script>/* kestic-lang */ location.replace('/kestic/de/');</script>"
    : "";
  const prePaintScript = '<script>document.documentElement.classList.add("js");</script>';
  const headPrePaint = opts.prePaintInHead === false ? "" : prePaintScript;
  const bodyPrePaint = opts.prePaintInBody === true ? prePaintScript : "";
  const css =
    opts.cssText ??
    "html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}";
  const hiddenAttr = opts.buttonHidden === true ? "hidden" : "";
  return `<!doctype html>
<html lang="${opts.htmlLang}">
<head>
  ${headPrePaint}
  <style>${css}</style>
  <link rel="alternate" hreflang="en" href="https://swissbite.github.io/kestic/" />
  <link rel="alternate" hreflang="de" href="https://swissbite.github.io/kestic/de/" />
  <link rel="alternate" hreflang="de-CH" href="https://swissbite.github.io/kestic/de-ch/" />
  <link rel="alternate" hreflang="x-default" href="https://swissbite.github.io/kestic/" />
  ${redirect}
</head>
<body>
  ${bodyPrePaint}
  <nav class="lang-switcher">
    <a href="/kestic/" data-lang-choice="en">EN</a>
    <a href="/kestic/de/" data-lang-choice="de">DE</a>
    <a href="/kestic/de-ch/" data-lang-choice="de-ch">DE-CH</a>
  </nav>
  <button class="theme-toggle" data-theme-toggle ${hiddenAttr} ${opts.extraAttr ?? ""}>${opts.componentText}</button>
  <a href="${opts.handbookHref}">Handbook</a>
  <a href="${milestonesHref}">${milestonesLabel}</a>
  <a href="/kestic/screenshots/hero.png" data-lightbox>Shot</a>
  <script>localStorage.setItem("kestic-lang", "de");</script>
</body>
</html>`;
}

function validHandbookHtml(homeHref: string, bodyHtml: string): string {
  return `<!doctype html>
<html>
<head>
  <script>document.documentElement.classList.add("js");</script>
  <style>html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}</style>
</head>
<body>
  <a href="${homeHref}">kestic</a>
  <button class="theme-toggle" data-theme-toggle aria-hidden="false">Theme</button>
  <article>${bodyHtml}</article>
</body>
</html>`;
}

function buildValidOnlineSite(root: string): void {
  mkdirSync(join(root, "de"), { recursive: true });
  mkdirSync(join(root, "de-ch"), { recursive: true });
  mkdirSync(join(root, "docs", "faq"), { recursive: true });
  mkdirSync(join(root, "de", "docs", "faq"), { recursive: true });
  mkdirSync(join(root, "de-ch", "docs", "faq"), { recursive: true });

  writeFileSync(
    join(root, "index.html"),
    validPageHtml({
      htmlLang: "en",
      handbookHref: "/kestic/docs/",
      redirectScript: true,
      componentText: "Theme: Enlarge Full size On this page opens in a new tab Open milestones",
    }),
  );
  writeFileSync(
    join(root, "de", "index.html"),
    validPageHtml({
      htmlLang: "de",
      handbookHref: "/kestic/de/docs/",
      redirectScript: false,
      componentText: "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab Offene Meilensteine (Englisch)",
    }),
  );
  writeFileSync(
    join(root, "de-ch", "index.html"),
    validPageHtml({
      htmlLang: "de-CH",
      handbookHref: "/kestic/de-ch/docs/",
      redirectScript: false,
      componentText: "Design: Vergrössern Originalgrösse Auf dieser Seite öffnet in neuem Tab Offene Meilensteine (Englisch) 25%",
    }),
  );

  for (const [dir, homeHref] of [
    ["docs", "/kestic/"],
    ["de/docs", "/kestic/de/"],
    ["de-ch/docs", "/kestic/de-ch/"],
  ] as const) {
    writeFileSync(
      join(root, dir, "index.html"),
      validHandbookHtml(homeHref, "<p>Inhalt</p>"),
    );
    writeFileSync(
      join(root, dir, "faq", "index.html"),
      validHandbookHtml(homeHref, "<p>FAQ</p>"),
    );
  }
}

// AC-M9-217-1 (b)-(c), AC-M9-217-3 (a)-(c), AC-M9-217-4 (a)-(b): post-build site i18n checks.
test("AC-M9-217-1 / AC-M9-217-3 / AC-M9-217-4: verifyOnlineSiteOutput validates routes, components, no-JS, and cross-links", () => {
  const temp = mkdtempSync(join(tmpdir(), "kestic-site-verify-"));
  try {
    buildValidOnlineSite(temp);
    verifyOnlineSiteOutput(temp);

    // Leaked English fallback or stale nach-mvp.md link fails AC-M9-217-1 (c).
    writeFileSync(
      join(temp, "de", "index.html"),
      validPageHtml({
        htmlLang: "de",
        handbookHref: "/kestic/de/docs/",
        redirectScript: false,
        componentText:
          "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab Offene Meilensteine (Englisch) (opens in a new tab)",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /leaked English fallback/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab nach-mvp.md",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /nach-mvp\.md/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de", "index.html"),
      validPageHtml({
        htmlLang: "de",
        handbookHref: "/kestic/de/docs/",
        redirectScript: false,
        componentText: "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab",
        milestonesHref: "https://github.com/Swissbite/kestic/milestone",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing localized component text.*\/milestones/);

    // Spaced percentage or ß in de-ch attributes fails AC-M9-217-1 (b).
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de-ch", "index.html"),
      validPageHtml({
        htmlLang: "de-CH",
        handbookHref: "/kestic/de-ch/docs/",
        redirectScript: false,
        componentText: "Design: Vergrössern Originalgrösse Auf dieser Seite öffnet in neuem Tab",
        extraAttr: 'aria-label="25 % Grösse"',
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /spaced percentage/);

    // Missing back-link on a nested handbook subpage fails AC-M9-217-4 (a).
    buildValidOnlineSite(temp);
    writeFileSync(join(temp, "de-ch", "docs", "faq", "index.html"), '<a href="/kestic/">kestic</a>');
    assert.throws(() => verifyOnlineSiteOutput(temp), /de-ch\/docs\/faq\/index\.html: missing cross-link/);

    // Script emitted after </html> fails HTML placement check.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de", "index.html"),
      `${validPageHtml({
        htmlLang: "de",
        handbookHref: "/kestic/de/docs/",
        redirectScript: false,
        componentText: "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab",
      })}<script>console.log(1)</script>`,
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /outside <\/html>/);

    // Missing redirect script on EN fails AC-M9-217-3 (a).
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: false,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing root browser-language redirect script/);

    // Redirect script leaked onto localized DE page fails AC-M9-217-3 (c).
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de", "index.html"),
      validPageHtml({
        htmlLang: "de",
        handbookHref: "/kestic/de/docs/",
        redirectScript: true,
        componentText: "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /must not contain root redirect script/);

    // ß inside de-ch visible prose fails, whereas ß inside <code>/<script> is ignored.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de-ch", "index.html"),
      validPageHtml({
        htmlLang: "de-CH",
        handbookHref: "/kestic/de-ch/docs/",
        redirectScript: false,
        componentText: "Design: Vergrössern Originalgrösse Auf dieser Seite öffnet in neuem Tab",
      }).replace("</body>", "<code>ß</code><script>const x = 'ß';</script></body>"),
    );
    verifyOnlineSiteOutput(temp);
    writeFileSync(
      join(temp, "de-ch", "index.html"),
      validPageHtml({
        htmlLang: "de-CH",
        handbookHref: "/kestic/de-ch/docs/",
        redirectScript: false,
        componentText: "Design: Vergrössern Originalgrösse Auf dieser Seite öffnet in neuem Tab",
      }).replace("</body>", "<p>Größe</p></body>"),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /still contains ß/);

    // Leaked ß or unrewritten /de/docs/ link inside de-ch/docs article fails AC-M9-389-2.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de-ch", "docs", "index.html"),
      `<a href="/kestic/de-ch/">kestic</a><article><p>Größe</p></article>`,
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /still contains ß/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de-ch", "docs", "index.html"),
      `<a href="/kestic/de-ch/">kestic</a><article><a href="/kestic/de/docs/faq/">FAQ</a></article>`,
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /links to \/kestic\/de\/docs\//);

    // Theme toggle with aria-hidden on child / attribute without hidden attr stays valid.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: '<span aria-hidden="true">Theme:</span> Enlarge Full size On this page opens in a new tab',
        extraAttr: 'aria-hidden="false"',
      }),
    );
    verifyOnlineSiteOutput(temp);

    // Missing classList.add("js") in <head> (even if placed in <body>) fails.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "de", "index.html"),
      validPageHtml({
        htmlLang: "de",
        handbookHref: "/kestic/de/docs/",
        redirectScript: false,
        componentText: "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab",
        prePaintInHead: false,
        prePaintInBody: true,
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing pre-paint classList\.add\("js"\)/);

    // hidden attribute on [data-theme-toggle] fails on showcase and handbook pages.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        buttonHidden: true,
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /must not carry the hidden attribute/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "docs", "faq", "index.html"),
      validHandbookHtml("/kestic/", "<p>FAQ</p>").replace("data-theme-toggle", "data-theme-toggle hidden"),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /docs\/faq\/index\.html:.*must not carry the hidden attribute/);

    // Astro-scoped html:not(.js)[data-astro-cid-...] .theme-toggle breaks the no-JS rule and must fail.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        cssText:
          "html:not(.js)[data-astro-cid-abc123] .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing unscoped html:not\(\.js\) \.theme-toggle/);

    // Unguarded @view-transition outside prefers-reduced-motion: no-preference must fail.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        cssText: "html:not(.js) .theme-toggle{display:none}@view-transition{navigation:auto}",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing @view-transition/);

    // Module script in <head> is deferred and must not count as a pre-paint js marker.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }).replace(
        '<script>document.documentElement.classList.add("js");</script>',
        '<script type="module">document.documentElement.classList.add("js");</script>',
      ),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing pre-paint classList\.add\("js"\)/);

    // Negated @media not (prefers-reduced-motion: no-preference) must fail.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        cssText:
          "html:not(.js) .theme-toggle{display:none}@media not (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing @view-transition/);

    // <script nomodule> and commented-out classList.add("js") must fail.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }).replace(
        '<script>document.documentElement.classList.add("js");</script>',
        '<script nomodule>document.documentElement.classList.add("js");</script>',
      ),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing pre-paint classList\.add\("js"\)/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }).replace(
        '<script>document.documentElement.classList.add("js");</script>',
        '<script>// document.documentElement.classList.add("js");</script>',
      ),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing pre-paint classList\.add\("js"\)/);

    // Descendant/pseudo selector, mismatched Astro cid scope, and missing theme-toggle class must fail.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        cssText:
          "html:not(.js) .theme-toggle .dot{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing unscoped html:not\(\.js\) \.theme-toggle/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        extraAttr: "data-astro-cid-btn",
        cssText:
          "html:not(.js) .theme-toggle[data-astro-cid-other]{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing unscoped html:not\(\.js\) \.theme-toggle/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        extraAttr: "data-astro-cid-btn",
        cssText:
          "html:not(.js) .theme-toggle[data-astro-cid-btn]{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      }),
    );
    verifyOnlineSiteOutput(temp);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }).replace('class="theme-toggle"', 'class="other-btn"'),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /must carry the theme-toggle class/);

    // Comma-separated media query list and extra unguarded @view-transition must fail.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        cssText:
          "html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: reduce), (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing @view-transition/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        cssText:
          "html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}@view-transition{navigation:auto}",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing @view-transition/);

    // Conditional @media around html:not(.js) .theme-toggle, CSS nesting, and display override must fail.
    for (const cssText of [
      "@media (max-width: 820px){html:not(.js) .theme-toggle{display:none}}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      "html:not(.js) .theme-toggle{.dot{display:none}}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      "html:not(.js) .theme-toggle{display:none;display:inline-flex}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
    ]) {
      buildValidOnlineSite(temp);
      writeFileSync(
        join(temp, "index.html"),
        validPageHtml({
          htmlLang: "en",
          handbookHref: "/kestic/docs/",
          redirectScript: true,
          componentText: "Theme: Enlarge Full size On this page opens in a new tab",
          cssText,
        }),
      );
      assert.throws(() => verifyOnlineSiteOutput(temp), /missing unscoped html:not\(\.js\) \.theme-toggle/);
    }

    // Nested conditional at-rules or navigation: none override inside @view-transition must fail.
    for (const cssText of [
      "html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: reduce){@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}}",
      "html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@media (prefers-reduced-motion: reduce){@view-transition{navigation:auto}}}",
      "html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@supports (not-a-prop: 1){@view-transition{navigation:auto}}}",
      "html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto;navigation:none}}",
    ]) {
      buildValidOnlineSite(temp);
      writeFileSync(
        join(temp, "index.html"),
        validPageHtml({
          htmlLang: "en",
          handbookHref: "/kestic/docs/",
          redirectScript: true,
          componentText: "Theme: Enlarge Full size On this page opens in a new tab",
          cssText,
        }),
      );
      assert.throws(() => verifyOnlineSiteOutput(temp), /missing @view-transition/);
    }

    // Static <html class="js"> on handbook, inert <noscript> marker in <head>, and second button lacking theme-toggle/cid must fail.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "docs", "index.html"),
      validHandbookHtml("/kestic/", "<p>Inhalt</p>").replace("<html>", '<html class="js">'),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /must not carry a static js class/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }).replace(
        '<script>document.documentElement.classList.add("js");</script>',
        '<noscript><script>document.documentElement.classList.add("js");</script></noscript>',
      ),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing pre-paint classList\.add\("js"\)/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }).replace(
        "class=\"theme-toggle\" data-theme-toggle",
        'class="theme-toggle" data-theme-toggle data-astro-cid-btn1><button class="other" data-theme-toggle data-astro-cid-btn2',
      ),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /must carry the theme-toggle class/);

    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
        extraAttr: "data-astro-cid-btn1",
        cssText:
          "html:not(.js) .theme-toggle[data-astro-cid-btn1]{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}",
      }).replace(
        "<button class=\"theme-toggle\" data-theme-toggle",
        '<button class="theme-toggle" data-theme-toggle data-astro-cid-btn2>Other</button><button class="theme-toggle" data-theme-toggle',
      ),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /missing unscoped html:not\(\.js\) \.theme-toggle/);

    // Non-ASCII characters like İ in an earlier <style> block must not shift </style> slicing for a subsequent <style>.
    buildValidOnlineSite(temp);
    writeFileSync(
      join(temp, "index.html"),
      validPageHtml({
        htmlLang: "en",
        handbookHref: "/kestic/docs/",
        redirectScript: true,
        componentText: "Theme: Enlarge Full size On this page opens in a new tab",
      }).replace(
        "<style>",
        "<style>/* İİİİİİİİ */</style><style>",
      ),
    );
    verifyOnlineSiteOutput(temp);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

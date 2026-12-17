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
  extraAttr?: string;
}): string {
  const redirect = opts.redirectScript
    ? "<script>/* kestic-lang */ location.replace('/kestic/de/');</script>"
    : "";
  return `<!doctype html>
<html lang="${opts.htmlLang}">
<head>
  <link rel="alternate" hreflang="en" href="https://swissbite.github.io/kestic/" />
  <link rel="alternate" hreflang="de" href="https://swissbite.github.io/kestic/de/" />
  <link rel="alternate" hreflang="de-CH" href="https://swissbite.github.io/kestic/de-ch/" />
  <link rel="alternate" hreflang="x-default" href="https://swissbite.github.io/kestic/" />
  ${redirect}
</head>
<body>
  <nav class="lang-switcher">
    <a href="/kestic/" data-lang-choice="en">EN</a>
    <a href="/kestic/de/" data-lang-choice="de">DE</a>
    <a href="/kestic/de-ch/" data-lang-choice="de-ch">DE-CH</a>
  </nav>
  <button data-theme-toggle hidden ${opts.extraAttr ?? ""}>${opts.componentText}</button>
  <a href="${opts.handbookHref}">Handbook</a>
  <a href="/kestic/screenshots/hero.png" data-lightbox>Shot</a>
  <script>localStorage.setItem("kestic-lang", "de");</script>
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
      componentText: "Theme: Enlarge Full size On this page opens in a new tab",
    }),
  );
  writeFileSync(
    join(root, "de", "index.html"),
    validPageHtml({
      htmlLang: "de",
      handbookHref: "/kestic/de/docs/",
      redirectScript: false,
      componentText: "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab",
    }),
  );
  writeFileSync(
    join(root, "de-ch", "index.html"),
    validPageHtml({
      htmlLang: "de-CH",
      handbookHref: "/kestic/de-ch/docs/",
      redirectScript: false,
      componentText: "Design: Vergrössern Originalgrösse Auf dieser Seite öffnet in neuem Tab 25%",
    }),
  );

  for (const [dir, homeHref] of [
    ["docs", "/kestic/"],
    ["de/docs", "/kestic/de/"],
    ["de-ch/docs", "/kestic/de-ch/"],
  ] as const) {
    writeFileSync(
      join(root, dir, "index.html"),
      `<a href="${homeHref}">kestic</a><article><p>Inhalt</p></article>`,
    );
    writeFileSync(
      join(root, dir, "faq", "index.html"),
      `<a href="${homeHref}">kestic</a><article><p>FAQ</p></article>`,
    );
  }
}

// AC-M9-217-1 (b)-(c), AC-M9-217-3 (a)-(c), AC-M9-217-4 (a)-(b): post-build site i18n checks.
test("AC-M9-217-1 / AC-M9-217-3 / AC-M9-217-4: verifyOnlineSiteOutput validates routes, components, no-JS, and cross-links", () => {
  const temp = mkdtempSync(join(tmpdir(), "kestic-site-verify-"));
  try {
    buildValidOnlineSite(temp);
    verifyOnlineSiteOutput(temp);

    // Leaked English fallback in German page fails AC-M9-217-1 (c).
    writeFileSync(
      join(temp, "de", "index.html"),
      validPageHtml({
        htmlLang: "de",
        handbookHref: "/kestic/de/docs/",
        redirectScript: false,
        componentText:
          "Design: Vergrößern Originalgröße Auf dieser Seite öffnet in neuem Tab (opens in a new tab)",
      }),
    );
    assert.throws(() => verifyOnlineSiteOutput(temp), /leaked English fallback/);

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
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

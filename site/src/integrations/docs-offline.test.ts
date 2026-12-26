// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import docsOffline, { REQUIRED_OFFLINE_PAGES, verifyOfflineHtmlDir } from "./docs-offline.ts";

function baselineOfflineHtml(
  lang: "en" | "de" | "de-CH",
  homeHref: string,
  enHref: string,
  deHref: string,
  deChHref: string,
  mainInnerHtml = '<h2 id="overview">Overview</h2><a href="#overview">Self</a>',
): string {
  return `<!doctype html>
<html lang="${lang}">
<head>
  <meta charset="utf-8" />
  <title>Test</title>
  <script>document.documentElement.classList.add("js");</script>
  <style>html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}</style>
</head>
<body>
  <a href="${homeHref}">Home</a>
  <a href="${enHref}">EN</a>
  <a href="${deHref}">DE</a>
  <a href="${deChHref}">DE-CH</a>
  <button class="theme-toggle" data-theme-toggle>Theme</button>
  <main id="main">${mainInnerHtml}</main>
  <script>console.log("ok");</script>
</body>
</html>`;
}

function withTempOfflineSite(
  fn: (dir: string) => void,
  customize?: (dir: string) => void,
): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "kestic-docs-offline-"));
  try {
    for (const rel of REQUIRED_OFFLINE_PAGES) {
      const full = path.join(dir, rel);
      fs.mkdirSync(path.dirname(full), { recursive: true });
      const depth = rel === "index.html" ? 0 : rel.split("/").length - 1;
      const rootPrefix = "../".repeat(depth);
      const locale = rel.startsWith("de-ch/") ? "de-ch" : rel.startsWith("de/") ? "de" : "en";
      const localRel = locale === "en" ? rel : rel.slice(locale.length + 1);
      const htmlLang = locale === "de-ch" ? "de-CH" : locale;
      const enHref = `${rootPrefix}${localRel}`;
      const deHref = `${rootPrefix}de/${localRel}`;
      const deChHref = `${rootPrefix}de-ch/${localRel}`;
      const homeHref =
        locale === "en" ? `${rootPrefix}index.html` : `${rootPrefix}${locale}/index.html`;
      const html = baselineOfflineHtml(htmlLang, homeHref, enHref, deHref, deChHref);
      fs.writeFileSync(full, html, "utf8");
    }
    customize?.(dir);
    fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

test("verifyOfflineHtmlDir rejects empty anchors, external scripts/stylesheets, and non-HTML assets", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /empty <a id=\.\.\.> anchor/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "faq/index.html"),
        '<html lang="en"><a id="empty"></a></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /external <script src=\.\.\.>/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "faq/index.html"),
        '<html lang="en"><script src="app.js"></script></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /Unexpected non-HTML asset/);
    },
    (dir) => {
      fs.writeFileSync(path.join(dir, "stray.txt"), "stray", "utf8");
    },
  );
});

test("verifyOfflineHtmlDir accepts a valid self-contained 39-page en+de+de-ch handbook", () => {
  assert.equal(REQUIRED_OFFLINE_PAGES.length, 39);
  withTempOfflineSite((dir) => {
    assert.doesNotThrow(() => verifyOfflineHtmlDir(dir));
  });
});

test("verifyOfflineHtmlDir rejects missing required German or Swiss German page", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(
        () => verifyOfflineHtmlDir(dir),
        /Missing required offline handbook page: de\/faq\/index\.html/,
      );
    },
    (dir) => {
      fs.rmSync(path.join(dir, "de/faq/index.html"));
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(
        () => verifyOfflineHtmlDir(dir),
        /Missing required offline handbook page: de-ch\/faq\/index\.html/,
      );
    },
    (dir) => {
      fs.rmSync(path.join(dir, "de-ch/faq/index.html"));
    },
  );
});

test("verifyOfflineHtmlDir rejects missing required page", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /Missing required offline handbook page: faq\/index\.html/);
    },
    (dir) => {
      fs.rmSync(path.join(dir, "faq/index.html"));
    },
  );
});

test("verifyOfflineHtmlDir rejects broken relative link", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /broken relative link/);
    },
    (dir) => {
      const target = path.join(dir, "guides/destinations/index.html");
      fs.writeFileSync(
        target,
        '<html lang="en"><a href="../../guides/does-not-exist/index.html">Broken</a></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /broken relative link/);
    },
    (dir) => {
      const target = path.join(dir, "de-ch/guides/destinations/index.html");
      fs.writeFileSync(
        target,
        '<html lang="de-CH"><h2 id="overview">Übersicht</h2><a href="../../../de/guides/does-not-exist/index.html">Broken</a></html>',
        "utf8",
      );
    },
  );
});

test("verifyOfflineHtmlDir rejects dead same-page and cross-page anchors", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /dead same-page anchor/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "faq/index.html"),
        '<html lang="en"><a href="#missing-anchor">Bad</a></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /dead anchor '#missing-target'/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "guides/destinations/index.html"),
        '<html lang="en"><a href="../../faq/index.html#missing-target">Bad</a></html>',
        "utf8",
      );
    },
  );
});

test("verifyOfflineHtmlDir rejects unquoted broken links and unquoted dead anchors", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /must end in index\.html/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "faq/index.html"),
        '<html lang="en"><a href=does-not-exist.html>Bad</a></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /broken relative link/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "faq/index.html"),
        '<html lang="en"><a href=missing/index.html>Bad</a></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /dead same-page anchor '#missing'/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "faq/index.html"),
        '<html lang="en"><a href=#missing>Bad</a></html>',
        "utf8",
      );
    },
  );
});

test("verifyOfflineHtmlDir strips script/style closing tags with trailing whitespace and quoted >", () => {
  withTempOfflineSite(
    (dir) => {
      assert.doesNotThrow(() => verifyOfflineHtmlDir(dir));
    },
    (dir) => {
      const html = `<!doctype html>
<html lang="en">
<head><meta charset="utf-8" /><title>İstanbul — Test</title><script>document.documentElement.classList.add("js");</script><style data-gt=">">/* İ <a href="/kestic/ignored"> */html:not(.js) .theme-toggle{display:none}@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}</style ></head>
<body>
  <button class="theme-toggle" data-theme-toggle>Theme</button>
  <main id="main"><h2 id="overview">Overview</h2><a href="#overview">Self</a></main>
  <script data-gt=">">const s = "<a href=dead.html>";</script >
</body>
</html>`;
      fs.writeFileSync(path.join(dir, "index.html"), html, "utf8");
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /must end in index\.html/);
    },
    (dir) => {
      const html = `<!doctype html>
<html lang="en">
<head><meta charset="utf-8" /><style>/* İ */</style></head>
<body><main id="main"><a href="broken.html">Broken</a></main></body>
</html>`;
      fs.writeFileSync(path.join(dir, "faq/index.html"), html, "utf8");
    },
  );
});

test("verifyOfflineHtmlDir rejects root-relative /kestic/ and /_astro/ paths", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /root-relative URL '\/kestic\/docs\/'/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "index.html"),
        '<html lang="en"><a href="/kestic/docs/">Bad</a></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /\/_astro\//);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "index.html"),
        '<html lang="en"><style>@font-face{src:url(/_astro/font.woff2)}</style></html>',
        "utf8",
      );
    },
  );
});

test("verifyOfflineHtmlDir rejects module scripts and duplicate IDs", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /<script type="module">/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "index.html"),
        '<html lang="en"><script type="module">export {};</script></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /duplicate id="dup"/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "index.html"),
        '<html lang="en"><h2 id="dup">A</h2><h2 id="dup">B</h2></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /nested <em>/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de/guides/destinations/index.html"),
        '<html lang="de"><em><em>Repository-URL</em>:</em>*</html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /broken emphasis marker '\*\*'/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de/explanation/concepts/index.html"),
        '<html lang="de"><em>rclone-Remote</em>:**</html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /broken emphasis marker '\*'/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de/guides/first-backup/index.html"),
        '<html lang="de"><em>Repository-URL</em>*</html>',
        "utf8",
      );
    },
  );
});

test("verifyOfflineHtmlDir enforces Swiss German orthography and h2 anchor parity on de-ch", () => {
  withTempOfflineSite(
    (dir) => {
      assert.doesNotThrow(() => verifyOfflineHtmlDir(dir));
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de-ch/faq/index.html"),
        baselineOfflineHtml(
          "de-CH",
          "../index.html",
          "../../faq/index.html",
          "../../de/faq/index.html",
          "index.html",
          '<h2 id="overview">Übersicht</h2><p>schliessen «In neuen Ordner» 25%</p><code>schließen 25 %</code>',
        ),
        "utf8",
      );
      fs.writeFileSync(
        path.join(dir, "de/faq/index.html"),
        baselineOfflineHtml(
          "de",
          "../index.html",
          "../../faq/index.html",
          "index.html",
          "../../de-ch/faq/index.html",
          '<h2 id="overview">Übersicht</h2><p>schließen „In neuen Ordner“ 25 %</p>',
        ),
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /still contains ß or „\/“/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de-ch/faq/index.html"),
        '<html lang="de-CH"><main id="main"><h2 id="overview">Übersicht</h2><p>schließen</p></main></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /still contains ß or „\/“/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de-ch/faq/index.html"),
        '<html lang="de-CH"><main id="main"><h2 id="overview">Übersicht</h2><button aria-label="Größe">OK</button></main></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /still contains spaced percentage/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de-ch/faq/index.html"),
        '<html lang="de-CH"><main id="main"><h2 id="overview">Übersicht</h2><p>50 %</p></main></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /missing <h2 id="extra-anchor"> anchor/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de/faq/index.html"),
        '<html lang="de"><main id="main"><h2 id="overview">Übersicht</h2><h2 id="extra-anchor">Extra</h2></main></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /unexpected <h2 id="extra-de-ch-anchor"> anchor/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de-ch/faq/index.html"),
        '<html lang="de-CH"><main id="main"><h2 id="overview">Übersicht</h2><h2 id="extra-de-ch-anchor">Extra</h2></main></html>',
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /data-lang-choice attribute is forbidden/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "de-ch/faq/index.html"),
        '<html lang="de-CH"><main id="main"><a href="index.html" data-lang-choice="de-ch">DE-CH</a><h2 id="overview">Übersicht</h2></main></html>',
        "utf8",
      );
    },
  );
});

// AC-M9-217-1 (d): offline handbook build drops showcase index.html and flattens en+de+de-ch output.
test("AC-M9-217-1 (d): docsOffline integration flattens en+de+de-ch handbook without showcase pages", () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "kestic-offline-int-"));
  try {
    const outDir = path.join(root, "dist-offline");
    const writePreFlattened = () => {
      for (const rel of REQUIRED_OFFLINE_PAGES) {
        const locale = rel.startsWith("de-ch/") ? "de-ch" : rel.startsWith("de/") ? "de" : "en";
        const htmlLang = locale === "de-ch" ? "de-CH" : locale;
        const sourceRel =
          locale === "en" ? `docs/${rel}` : `${locale}/docs/${rel.slice(locale.length + 1)}`;
        const full = path.join(outDir, sourceRel);
        fs.mkdirSync(path.dirname(full), { recursive: true });
        fs.writeFileSync(
          full,
          baselineOfflineHtml(htmlLang, "index.html", "index.html", "index.html", "index.html"),
          "utf8",
        );
      }
    };

    writePreFlattened();
    // Simulate showcase index.html emitted before docsOffline flattens dist-offline/.
    fs.writeFileSync(path.join(outDir, "index.html"), "<html>showcase stub</html>", "utf8");

    const hook = docsOffline().hooks["astro:build:done"];
    assert.ok(hook !== undefined);
    void hook({
      dir: pathToFileURL(outDir),
      logger: { info() {} },
    } as unknown as Parameters<typeof hook>[0]);

    const flattenedIndex = fs.readFileSync(path.join(outDir, "index.html"), "utf8");
    assert.ok(!flattenedIndex.includes("showcase stub"));
    assert.equal(fs.existsSync(path.join(outDir, "de/index.html")), true);
    assert.equal(fs.existsSync(path.join(outDir, "de-ch/index.html")), true);

    // Missing de-ch/docs directory must fail the offline build.
    fs.rmSync(outDir, { recursive: true, force: true });
    writePreFlattened();
    fs.rmSync(path.join(outDir, "de-ch"), { recursive: true, force: true });
    assert.throws(
      () =>
        hook({
          dir: pathToFileURL(outDir),
          logger: { info() {} },
        } as unknown as Parameters<typeof hook>[0]),
      /did not emit Swiss German handbook pages/,
    );
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("verifyOfflineHtmlDir enforces pre-paint js marker, no hidden on theme toggle, html:not(.js) CSS, and view-transition", () => {
  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /missing pre-paint classList\.add\("js"\)/);
    },
    (dir) => {
      const target = path.join(dir, "faq/index.html");
      fs.writeFileSync(
        target,
        fs.readFileSync(target, "utf8").replace('document.documentElement.classList.add("js");', ""),
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /must not carry the hidden attribute/);
    },
    (dir) => {
      const target = path.join(dir, "de/faq/index.html");
      fs.writeFileSync(
        target,
        fs.readFileSync(target, "utf8").replace("data-theme-toggle", "data-theme-toggle hidden"),
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /missing unscoped html:not\(\.js\) \.theme-toggle/);
    },
    (dir) => {
      const target = path.join(dir, "index.html");
      fs.writeFileSync(
        target,
        fs.readFileSync(target, "utf8").replace("html:not(.js) .theme-toggle{display:none}", ""),
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /missing pre-paint classList\.add\("js"\)/);
    },
    (dir) => {
      const target = path.join(dir, "faq/index.html");
      fs.writeFileSync(
        target,
        fs
          .readFileSync(target, "utf8")
          .replace('<script>document.documentElement.classList.add("js");</script>', '<script nomodule>document.documentElement.classList.add("js");</script>'),
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /missing @view-transition/);
    },
    (dir) => {
      const target = path.join(dir, "index.html");
      fs.writeFileSync(
        target,
        fs
          .readFileSync(target, "utf8")
          .replace("@media (prefers-reduced-motion: no-preference){@view-transition{navigation:auto}}", ""),
        "utf8",
      );
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /must not carry a static js class/);
    },
    (dir) => {
      const target = path.join(dir, "index.html");
      fs.writeFileSync(
        target,
        fs.readFileSync(target, "utf8").replace('<html lang="en">', '<html lang="en" class="js">'),
        "utf8",
      );
    },
  );
});

function mediaBlockContains(css: string, query: string, needle: string): boolean {
  const header = `@media ${query}`;
  let idx = 0;
  while ((idx = css.indexOf(header, idx)) !== -1) {
    const openBrace = css.indexOf("{", idx + header.length);
    if (openBrace === -1) return false;
    let depth = 0;
    for (let i = openBrace; i < css.length; i += 1) {
      if (css[i] === "{") depth += 1;
      else if (css[i] === "}") {
        depth -= 1;
        if (depth === 0) {
          if (css.slice(openBrace + 1, i).includes(needle)) return true;
          idx = i + 1;
          break;
        }
      }
    }
    if (depth !== 0) return false;
  }
  return false;
}

test("docs.css .page-toc breakpoints match docs-nav.ts matchMedia query", () => {
  const docsCss = fs.readFileSync(new URL("../styles/docs.css", import.meta.url), "utf8");
  const docsNav = fs.readFileSync(new URL("../scripts/docs-nav.ts", import.meta.url), "utf8");

  assert.equal(
    mediaBlockContains(
      "@media (min-width: 1180px) { .sidebar { color: blue; } .page-toc { position: sticky; } }",
      "(min-width: 1180px)",
      ".page-toc {",
    ),
    true,
    "preceding rule inside @media block must still match",
  );
  assert.equal(
    mediaBlockContains(
      "@media (max-width: 1179.98px) { .unrelated { color: red; } }\n.page-toc { grid-column: 2; }",
      "(max-width: 1179.98px)",
      ".page-toc {",
    ),
    false,
    ".page-toc outside @media block must not match across closing brace",
  );
  assert.match(
    docsNav,
    /window\.matchMedia\("\(min-width: 1180px\)"\)/,
    "docs-nav.ts must keep the wide viewport query at (min-width: 1180px)",
  );
  assert.equal(
    mediaBlockContains(docsCss, "(min-width: 1180px)", ".page-toc {"),
    true,
    "docs.css must style desktop .page-toc inside @media (min-width: 1180px)",
  );
  assert.equal(
    mediaBlockContains(docsCss, "(max-width: 1179.98px)", ".page-toc {"),
    true,
    "docs.css must style mobile/drawer .page-toc inside @media (max-width: 1179.98px)",
  );
});

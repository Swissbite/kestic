// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import docsOffline, { REQUIRED_OFFLINE_PAGES, verifyOfflineHtmlDir } from "./docs-offline.ts";

function baselineOfflineHtml(lang: "en" | "de", homeHref: string, switchHref: string): string {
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
  <a href="${switchHref}">Switch</a>
  <button class="theme-toggle" data-theme-toggle>Theme</button>
  <main id="main"><h2 id="overview">Overview</h2><a href="#overview">Self</a></main>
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
      const isDe = rel.startsWith("de/");
      const localRel = isDe ? rel.slice(3) : rel;
      const switchHref = isDe
        ? `${rootPrefix}${localRel}`
        : `${rootPrefix}de/${localRel}`;
      const html = baselineOfflineHtml(isDe ? "de" : "en", `${rootPrefix}index.html`, switchHref);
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
      fs.writeFileSync(path.join(dir, "faq/index.html"), '<a id="empty"></a>', "utf8");
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /external <script src=\.\.\.>/);
    },
    (dir) => {
      fs.writeFileSync(path.join(dir, "faq/index.html"), '<script src="app.js"></script>', "utf8");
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

test("verifyOfflineHtmlDir accepts a valid self-contained 26-page en+de handbook", () => {
  withTempOfflineSite((dir) => {
    assert.doesNotThrow(() => verifyOfflineHtmlDir(dir));
  });
});

test("verifyOfflineHtmlDir rejects missing required German page", () => {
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
        '<a href="../../guides/does-not-exist/index.html">Broken</a>',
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
      fs.writeFileSync(path.join(dir, "faq/index.html"), '<a href="#missing-anchor">Bad</a>', "utf8");
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /dead anchor '#missing-target'/);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "guides/destinations/index.html"),
        '<a href="../../faq/index.html#missing-target">Bad</a>',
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
      fs.writeFileSync(path.join(dir, "faq/index.html"), "<a href=does-not-exist.html>Bad</a>", "utf8");
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /broken relative link/);
    },
    (dir) => {
      fs.writeFileSync(path.join(dir, "faq/index.html"), "<a href=missing/index.html>Bad</a>", "utf8");
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /dead same-page anchor '#missing'/);
    },
    (dir) => {
      fs.writeFileSync(path.join(dir, "faq/index.html"), "<a href=#missing>Bad</a>", "utf8");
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
      fs.writeFileSync(path.join(dir, "index.html"), '<a href="/kestic/docs/">Bad</a>', "utf8");
    },
  );

  withTempOfflineSite(
    (dir) => {
      assert.throws(() => verifyOfflineHtmlDir(dir), /\/_astro\//);
    },
    (dir) => {
      fs.writeFileSync(
        path.join(dir, "index.html"),
        '<style>@font-face{src:url(/_astro/font.woff2)}</style>',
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
        '<script type="module">export {};</script>',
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
        '<h2 id="dup">A</h2><h2 id="dup">B</h2>',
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
        "<em><em>Repository-URL</em>:</em>*",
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
        "<em>rclone-Remote</em>:**",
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
        "<em>Repository-URL</em>*",
        "utf8",
      );
    },
  );
});

// AC-M9-217-1 (d): offline handbook build drops showcase index.html and rejects de-ch output.
test("AC-M9-217-1 (d): docsOffline integration flattens en+de handbook without showcase or de-ch pages", () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "kestic-offline-int-"));
  try {
    const outDir = path.join(root, "dist-offline");
    for (const rel of REQUIRED_OFFLINE_PAGES) {
      const sourceRel = rel.startsWith("de/") ? `de/docs/${rel.slice(3)}` : `docs/${rel}`;
      const full = path.join(outDir, sourceRel);
      fs.mkdirSync(path.dirname(full), { recursive: true });
      fs.writeFileSync(full, baselineOfflineHtml(rel.startsWith("de/") ? "de" : "en", "index.html", "index.html"), "utf8");
    }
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
    assert.equal(fs.existsSync(path.join(outDir, "de-ch")), false);

    // Presence of de-ch directory must fail the offline build.
    for (const rel of REQUIRED_OFFLINE_PAGES) {
      const sourceRel = rel.startsWith("de/") ? `de/docs/${rel.slice(3)}` : `docs/${rel}`;
      const full = path.join(outDir, sourceRel);
      fs.mkdirSync(path.dirname(full), { recursive: true });
      fs.writeFileSync(full, baselineOfflineHtml(rel.startsWith("de/") ? "de" : "en", "index.html", "index.html"), "utf8");
    }
    fs.mkdirSync(path.join(outDir, "de-ch"), { recursive: true });
    assert.throws(
      () =>
        hook({
          dir: pathToFileURL(outDir),
          logger: { info() {} },
        } as unknown as Parameters<typeof hook>[0]),
      /must not emit de-ch/,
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

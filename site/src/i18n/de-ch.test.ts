// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import test from "node:test";
import { collectDocOutline } from "../docs-markdown.ts";
import { toSwissGermanDocsHtml, toSwissGermanText } from "./de-ch.ts";
import { docSlugFromId, getDocsChrome, isGermanDocId } from "./docs-chrome.ts";

test("toSwissGermanText converts eszett, German quotes, and spaced percentages", () => {
  assert.equal(
    toSwissGermanText("Größe schließen, „Hallo“ und 25 % oder 100\u00a0% fertig."),
    "Grösse schliessen, «Hallo» und 25% oder 100% fertig.",
  );
  assert.equal(toSwissGermanText("100 % Auslastung"), "100% Auslastung");
  assert.equal(
    toSwissGermanText("Bis zu 25\n% und 50  % sowie 75\u202f% sparen"),
    "Bis zu 25% und 50% sowie 75% sparen",
  );
  assert.ok(!/\d\s+%/.test(toSwissGermanText("Bis zu 25\n%")));
});

test("toSwissGermanDocsHtml transforms prose, preserves code/pre/attributes, and rewrites /de/docs/ links", () => {
  const input = [
    '<h2 id="wrong_password" data-title="Größe">Passwort „schließen“ (25 %)</h2>',
    '<p>Siehe <a href="/kestic/de/docs/guides/exclude-rules/#ausschluss">Ausschluss-Regeln</a> ',
    "und <a href='/kestic/de/docs/'>Startseite</a> sowie ",
    '<a data-href="/kestic/de/docs/x/" href="/kestic/de/docs/faq/">FAQ</a> und ',
    '<a title="siehe href=/kestic/de/docs/faq/" href="/kestic/de/docs/faq/">FAQ</a> und ',
    '<a href="https://example.com/straße">Extern</a>.</p>',
    "<p>Nutzen Sie <code>--exclude-larger-than 25 % „test“ ß</code> im Terminal.</p>",
    '<pre><code># ß „nicht ändern“ 25 %</code></pre>',
  ].join("");

  const output = toSwissGermanDocsHtml(input, "/kestic");
  assert.ok(output.includes('<h2 id="wrong_password" data-title="Größe">Passwort «schliessen» (25%)</h2>'));
  assert.ok(output.includes('href="/kestic/de-ch/docs/guides/exclude-rules/#ausschluss"'));
  assert.ok(output.includes("href='/kestic/de-ch/docs/'"));
  assert.ok(output.includes('<a data-href="/kestic/de/docs/x/" href="/kestic/de-ch/docs/faq/">FAQ</a>'));
  assert.ok(output.includes('<a title="siehe href=/kestic/de/docs/faq/" href="/kestic/de-ch/docs/faq/">FAQ</a>'));
  assert.ok(output.includes('href="https://example.com/straße"'));
  assert.ok(output.includes("<code>--exclude-larger-than 25 % „test“ ß</code>"));
  assert.ok(output.includes("<pre><code># ß „nicht ändern“ 25 %</code></pre>"));
});

test("toSwissGermanDocsHtml preserves script and style blocks containing < characters", () => {
  const input = [
    '<script>if (a < b) { let s = "Größe „test“ 25 %"; }</script>',
    "<style>/* a < b; Größe „test“ 25 % */</style>",
    '<p>Vor <code>a < b; Größe „test“ 25 %</code> und <a href=/kestic/de/docs/faq/>FAQ</a>: ',
    'Größe schließen (25 %) <a href="/kestic/de/docs/faq/">FAQ</a></p>',
  ].join("");

  const output = toSwissGermanDocsHtml(input, "/kestic");
  assert.ok(output.includes('<script>if (a < b) { let s = "Größe „test“ 25 %"; }</script>'));
  assert.ok(output.includes("<style>/* a < b; Größe „test“ 25 % */</style>"));
  assert.ok(output.includes("<code>a < b; Größe „test“ 25 %</code>"));
  assert.ok(output.includes("<a href=/kestic/de-ch/docs/faq/>FAQ</a>"));
  assert.ok(output.includes('Grösse schliessen (25%) <a href="/kestic/de-ch/docs/faq/">FAQ</a>'));
  assert.equal(
    toSwissGermanDocsHtml("<p>Bis zu <span>25&nbsp;%</span> sparen</p>", "/kestic"),
    "<p>Bis zu <span>25%</span> sparen</p>",
  );
  assert.equal(
    toSwissGermanDocsHtml("<div>a < b und <code>ß</code> schließen (25 %)</div>", "/kestic"),
    "<div>a < b und <code>ß</code> schliessen (25%)</div>",
  );
  assert.equal(
    toSwissGermanDocsHtml("<div>a < b und Größe schließen (25 %)</div>", "/kestic"),
    "<div>a < b und Grösse schliessen (25%)</div>",
  );
  assert.equal(
    toSwissGermanDocsHtml("<!--><p>Größe schließen (25 %)</p>", "/kestic"),
    "<!--><p>Grösse schliessen (25%)</p>",
  );
  assert.equal(
    toSwissGermanDocsHtml("<!---><p>Größe schließen (25 %)</p>", "/kestic"),
    "<!---><p>Grösse schliessen (25%)</p>",
  );
  assert.equal(
    toSwissGermanDocsHtml("<!DOCTYPE html><p>Größe schließen (25 %)</p>", "/kestic"),
    "<!DOCTYPE html><p>Grösse schliessen (25%)</p>",
  );
  assert.equal(
    toSwissGermanDocsHtml('<code><span title="</code>">Größe „a“ 25 %</span></code>', "/kestic"),
    '<code><span title="</code>">Größe „a“ 25 %</span></code>',
  );
  assert.equal(
    toSwissGermanDocsHtml('<code><!-- </code> -->Größe „a“ 25 %</code>', "/kestic"),
    '<code><!-- </code> -->Größe „a“ 25 %</code>',
  );
  assert.equal(
    toSwissGermanDocsHtml("<code data-x=foo/>Größe</code>", "/kestic"),
    "<code data-x=foo/>Größe</code>",
  );
  assert.equal(
    toSwissGermanDocsHtml('<script data-x=foo/>const s = "Größe";</script>', "/kestic"),
    '<script data-x=foo/>const s = "Größe";</script>',
  );
  assert.equal(
    toSwissGermanDocsHtml('<a/href="/kestic/de/docs/faq/">Link</a>', "/kestic"),
    '<a/href="/kestic/de-ch/docs/faq/">Link</a>',
  );
  assert.equal(
    toSwissGermanDocsHtml('<a / href="/kestic/de/docs/faq/">Link</a>', "/kestic"),
    '<a / href="/kestic/de-ch/docs/faq/">Link</a>',
  );
  assert.equal(
    toSwissGermanDocsHtml('<a href="/kestic/de/docs">Start</a>', "/kestic"),
    '<a href="/kestic/de-ch/docs">Start</a>',
  );
  assert.equal(
    toSwissGermanDocsHtml('<a href="/kestic/de/docs-other">Other</a>', "/kestic"),
    '<a href="/kestic/de/docs-other">Other</a>',
  );
  assert.equal(
    toSwissGermanDocsHtml('<h2 id="h">Bis zu 25&#160;% und 50&#x0A0;% schließen</h2>', "/kestic"),
    '<h2 id="h">Bis zu 25% und 50% schliessen</h2>',
  );
});

test("collectDocOutline preserves inline code in de-ch H2 TOC entries", () => {
  const md = [
    "## Limit `25 % „foo“ ß` schließen",
    "",
    "## Wert <code>ß</code> prüfen",
    "",
    '<h2 id="custom">Wert <code title="a>b">a ß „x“ 10 %</code> prüfen</h2>',
  ].join("\n");
  const outline = collectDocOutline(md, toSwissGermanText);
  assert.equal(outline.h2Headings[0]?.text, "Limit 25 % „foo“ ß schliessen");
  assert.equal(outline.h2Headings[1]?.text, "Wert ß prüfen");
  assert.equal(outline.h2Headings[2]?.id, "custom");
  assert.equal(outline.h2Headings[2]?.text, "Wert a ß „x“ 10 % prüfen");
  const nbspOutline = collectDocOutline("## Bis zu 25&nbsp;% schließen", toSwissGermanText);
  assert.equal(nbspOutline.h2Headings[0]?.text, "Bis zu 25% schliessen");
  assert.deepEqual(
    collectDocOutline('## Wert <code title="<!--">ß</code> schließen', toSwissGermanText).h2Headings,
    [{ id: "wert-ß-schließen", text: "Wert ß schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## __fett__ schließen", toSwissGermanText).h2Headings,
    [{ id: "fett-schließen", text: "fett schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## Bis zu 25&#160;% schließen", toSwissGermanText).h2Headings,
    [{ id: "bis-zu-25-schließen", text: "Bis zu 25% schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## Wert <code data-x=foo/>ß</code> schließen", toSwissGermanText).h2Headings,
    [{ id: "wert-ß-schließen", text: "Wert ß schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## Wert x<y <!-- x --> schließen", toSwissGermanText).h2Headings,
    [{ id: "wert-xy--schließen", text: "Wert x<y  schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## __a_b__ schließen", toSwissGermanText).h2Headings,
    [{ id: "a_b-schließen", text: "a_b schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## __RESTIC_PASSWORD__ schließen", toSwissGermanText).h2Headings,
    [{ id: "restic_password-schließen", text: "RESTIC_PASSWORD schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## __a _b_ c__ schließen", toSwissGermanText).h2Headings,
    [{ id: "a-b-c-schließen", text: "a b c schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## Bis zu 25&#0160;% schließen", toSwissGermanText).h2Headings,
    [{ id: "bis-zu-25-schließen", text: "Bis zu 25% schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## __a__ und __b__ schließen", toSwissGermanText).h2Headings,
    [{ id: "a-und-b-schließen", text: "a und b schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline("## ___a___ schließen", toSwissGermanText).h2Headings,
    [{ id: "a-schließen", text: "a schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline('## Wert x<y <code title="<!--">ß</code> schließen', toSwissGermanText)
      .h2Headings,
    [{ id: "wert-xy-ß-schließen", text: "Wert x<y ß schliessen" }],
  );
  assert.deepEqual(
    collectDocOutline('x<y\n\n<h2 id="h">Titel</h2>', toSwissGermanText).h2Headings,
    [{ id: "h", text: "Titel" }],
  );
});

test("docs-chrome derives de-ch labels from de and resolves German doc IDs", () => {
  const en = getDocsChrome("en");
  const de = getDocsChrome("de");
  const ch = getDocsChrome("de-ch");
  assert.equal(en.htmlLang, "en");
  assert.equal(en.handbookTitle, "Kestic Handbook");
  assert.equal(de.htmlLang, "de");
  assert.equal(ch.htmlLang, "de-CH");
  assert.equal(ch.handbookTitle, "Kestic-Handbuch");
  assert.equal(ch.sections.overview, "Übersicht");

  assert.equal(isGermanDocId("de"), true);
  assert.equal(isGermanDocId("de/index"), true);
  assert.equal(isGermanDocId("de/guides/first-backup"), true);
  assert.equal(isGermanDocId("guides/first-backup"), false);

  assert.equal(docSlugFromId("de"), "");
  assert.equal(docSlugFromId("de/index.md"), "");
  assert.equal(docSlugFromId("de/guides/first-backup.md"), "guides/first-backup");
  assert.equal(docSlugFromId("index.md"), "");
});

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import test from "node:test";
import { toSwissGermanDocsHtml, toSwissGermanText } from "./de-ch.ts";

test("toSwissGermanText converts eszett, German quotes, and spaced percentages", () => {
  assert.equal(
    toSwissGermanText("Größe schließen, „Hallo“ und 25 % oder 100\u00a0% fertig."),
    "Grösse schliessen, «Hallo» und 25% oder 100% fertig.",
  );
  assert.equal(toSwissGermanText("100 % Auslastung"), "100% Auslastung");
});

test("toSwissGermanDocsHtml transforms prose, preserves code/pre/attributes, and rewrites /de/docs/ links", () => {
  const input = [
    '<h2 id="wrong_password" data-title="Größe">Passwort „schließen“ (25 %)</h2>',
    '<p>Siehe <a href="/kestic/de/docs/guides/exclude-rules/#ausschluss">Ausschluss-Regeln</a> ',
    "und <a href='/kestic/de/docs/'>Startseite</a> sowie ",
    '<a href="https://example.com/straße">Extern</a>.</p>',
    "<p>Nutzen Sie <code>--exclude-larger-than 25 % „test“ ß</code> im Terminal.</p>",
    '<pre><code># ß „nicht ändern“ 25 %</code></pre>',
  ].join("");

  const output = toSwissGermanDocsHtml(input, "/kestic");
  assert.ok(output.includes('<h2 id="wrong_password" data-title="Größe">Passwort «schliessen» (25%)</h2>'));
  assert.ok(output.includes('href="/kestic/de-ch/docs/guides/exclude-rules/#ausschluss"'));
  assert.ok(output.includes("href='/kestic/de-ch/docs/'"));
  assert.ok(output.includes('href="https://example.com/straße"'));
  assert.ok(output.includes("<code>--exclude-larger-than 25 % „test“ ß</code>"));
  assert.ok(output.includes("<pre><code># ß „nicht ändern“ 25 %</code></pre>"));
});

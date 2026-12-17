// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { allScreenshotSpecs } from "../screenshots.ts";
import { collectScreenshotEntries, syncScreenshots } from "./screenshots.ts";

function fakePngHeader(width: number, height: number): Buffer {
  const buf = Buffer.alloc(24);
  Buffer.from("89504e470d0a1a0a", "hex").copy(buf, 0);
  buf.writeUInt32BE(width, 16);
  buf.writeUInt32BE(height, 20);
  return buf;
}

test("manifest includes distinct light and dark wide screenshots for en and de", () => {
  const uniqueFiles = new Set(collectScreenshotEntries(allScreenshotSpecs).map((e) => e.file));
  assert.equal(allScreenshotSpecs.length, 6);
  assert.equal(uniqueFiles.size, 24);
  assert.ok(uniqueFiles.has("m6-overview-reasons-wide-en.png"));
  assert.ok(uniqueFiles.has("m6-overview-reasons-dark-wide-en.png"));
  assert.ok(uniqueFiles.has("m6-overview-reasons-wide-de.png"));
  assert.ok(uniqueFiles.has("m6-overview-reasons-dark-wide-de.png"));
});

test("syncScreenshots copies all 24 unique screenshots and fails when any locale screenshot is missing or wrong size", () => {
  const temp = mkdtempSync(join(tmpdir(), "kestic-shots-"));
  try {
    const sourceDir = join(temp, "source");
    const targetDir = join(temp, "target");
    mkdirSync(sourceDir, { recursive: true });

    const uniqueFiles = Array.from(new Set(collectScreenshotEntries(allScreenshotSpecs).map((e) => e.file)));
    for (const file of uniqueFiles) {
      writeFileSync(join(sourceDir, file), fakePngHeader(1180, 740));
    }

    const ok = syncScreenshots(allScreenshotSpecs, sourceDir, targetDir, false);
    assert.equal(ok.copiedCount, 24);
    assert.equal(ok.uniqueCount, 24);
    assert.ok(existsSync(join(targetDir, "m6-overview-reasons-wide-de.png")));

    // Missing a single German dark screenshot fails when allowMissing=false.
    rmSync(join(sourceDir, "m2-retention-dark-wide-de-command.png"));
    assert.throws(
      () => syncScreenshots(allScreenshotSpecs, sourceDir, targetDir, false),
      /m2-retention-dark-wide-de-command\.png: missing/,
    );

    // Wrong dimensions fail when allowMissing=false.
    writeFileSync(join(sourceDir, "m2-retention-dark-wide-de-command.png"), fakePngHeader(800, 600));
    assert.throws(
      () => syncScreenshots(allScreenshotSpecs, sourceDir, targetDir, false),
      /m2-retention-dark-wide-de-command\.png: 800x600, manifest says 1180x740/,
    );

    // allowMissing=true warns and copies the remaining 23 valid files.
    const warnings: string[] = [];
    const partial = syncScreenshots(allScreenshotSpecs, sourceDir, targetDir, true, (msg) =>
      warnings.push(msg),
    );
    assert.equal(partial.copiedCount, 23);
    assert.equal(warnings.length, 1);
    assert.ok(warnings[0]?.includes("m2-retention-dark-wide-de-command.png"));
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

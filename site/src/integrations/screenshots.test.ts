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

// AC-M9-217-2 (a): manifest declares 1180x740 light and dark screenshots for en, de, and de-ch.
test("AC-M9-217-2 (a): manifest includes distinct 1180x740 light and dark screenshots for en, de, and de-ch", () => {
  const uniqueFiles = new Set(collectScreenshotEntries(allScreenshotSpecs).map((e) => e.file));
  assert.equal(allScreenshotSpecs.length, 6);
  assert.equal(uniqueFiles.size, 24);
  for (const spec of allScreenshotSpecs) {
    assert.equal(spec.width, 1180, `${spec.id} width`);
    assert.equal(spec.height, 740, `${spec.id} height`);
    if (spec.crop) {
      assert.ok(spec.crop.x >= 0 && spec.crop.y >= 0, `${spec.id}.crop origin`);
      assert.ok(spec.crop.width > 0 && spec.crop.height > 0, `${spec.id}.crop size`);
      assert.ok(
        spec.crop.x + spec.crop.width <= spec.width && spec.crop.y + spec.crop.height <= spec.height,
        `${spec.id}.crop bounds`
      );
    }
    for (const locale of ["en", "de", "de-ch"] as const) {
      assert.ok(spec.files[locale].file.endsWith(".png"), `${spec.id}.${locale}.file`);
      assert.ok(spec.files[locale].darkFile.endsWith(".png"), `${spec.id}.${locale}.darkFile`);
      const crop = spec.files[locale].crop;
      if (crop) {
        assert.ok(crop.x >= 0 && crop.y >= 0, `${spec.id}.${locale}.crop origin`);
        assert.ok(crop.width > 0 && crop.height > 0, `${spec.id}.${locale}.crop size`);
        assert.ok(
          crop.x + crop.width <= spec.width && crop.y + crop.height <= spec.height,
          `${spec.id}.${locale}.crop bounds`
        );
      }
    }
  }
  assert.ok(uniqueFiles.has("m6-overview-reasons-wide-en.png"));
  assert.ok(uniqueFiles.has("m6-overview-reasons-dark-wide-en.png"));
  assert.ok(uniqueFiles.has("m6-overview-reasons-wide-de.png"));
  assert.ok(uniqueFiles.has("m6-overview-reasons-dark-wide-de.png"));
});

// AC-M9-217-2 (c): missing, corrupt, wrong-sized, or out-of-bounds screenshots fail build unless allowMissing=true.
test("AC-M9-217-2 (c): syncScreenshots validates all locales and handles corrupt files and shared crop failures", () => {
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

    // Corrupt/truncated file reports a warning instead of throwing under allowMissing=true.
    writeFileSync(join(sourceDir, "m2-retention-dark-wide-de-command.png"), Buffer.from("not-a-png"));
    assert.throws(
      () => syncScreenshots(allScreenshotSpecs, sourceDir, targetDir, false),
      /m2-retention-dark-wide-de-command\.png: not a PNG file/,
    );
    const warnings: string[] = [];
    const partial = syncScreenshots(allScreenshotSpecs, sourceDir, targetDir, true, (msg) =>
      warnings.push(msg),
    );
    assert.equal(partial.copiedCount, 23);
    assert.equal(warnings.length, 1);
    assert.ok(warnings[0]?.includes("m2-retention-dark-wide-de-command.png: not a PNG file"));

    // A shared file with an invalid de-ch crop override is NOT copied even though de passes.
    writeFileSync(join(sourceDir, "m2-retention-dark-wide-de-command.png"), fakePngHeader(1180, 740));
    const heroSpec = allScreenshotSpecs[0]!;
    const badCropSpecs = [
      {
        ...heroSpec,
        files: {
          ...heroSpec.files,
          "de-ch": {
            ...heroSpec.files["de-ch"],
            crop: { x: 0, y: 0, width: 2000, height: 500 },
          },
        },
      },
    ];
    const sharedWarnings: string[] = [];
    const sharedRes = syncScreenshots(badCropSpecs, sourceDir, targetDir, true, (msg) =>
      sharedWarnings.push(msg),
    );
    assert.equal(sharedRes.copiedCount, 2); // only en light+dark copied; shared de/de-ch skipped
    assert.ok(sharedWarnings[0]?.includes("lies outside the image"));
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import path from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import docsLinks from "./docs-links.ts";

interface UrlNode {
  type: "link" | "definition";
  url: string;
}

interface PluginInstance {
  link?: (node: UrlNode, ctx: { fileURL?: URL; setField: (n: UrlNode, k: "url", v: string) => void }) => void;
  definition?: (
    node: UrlNode,
    ctx: { fileURL?: URL; setField: (n: UrlNode, k: "url", v: string) => void },
  ) => void;
}

function setupPlugin(offline: boolean): PluginInstance {
  const plugins: PluginInstance[] = [];
  const integration = docsLinks({ offline });
  const hook = integration.hooks["astro:config:setup"];
  assert.ok(hook !== undefined);
  const mockConfig = {
    base: "/kestic",
    markdown: {
      processor: {
        options: {
          mdastPlugins: plugins,
        },
      },
    },
  };
  void hook({ config: mockConfig } as unknown as Parameters<typeof hook>[0]);
  const plugin = plugins[0];
  assert.ok(plugin !== undefined);
  return plugin;
}

const destinationsFile = fileURLToPath(
  new URL("../content/docs/guides/destinations.md", import.meta.url),
);
const deDestinationsFile = fileURLToPath(
  new URL("../content/docs/de/guides/destinations.md", import.meta.url),
);

test("docsLinks registers both link and definition visitors and rewrites reference definitions", () => {
  for (const [offline, expected] of [
    [false, "/kestic/docs/reference/known-limitations/#append-only-destinations"],
    [true, "../../reference/known-limitations/index.html#append-only-destinations"],
  ] as const) {
    const plugin = setupPlugin(offline);
    assert.ok(typeof plugin.link === "function");
    assert.ok(typeof plugin.definition === "function");

    const defNode: UrlNode = {
      type: "definition",
      url: "../reference/known-limitations.md#append-only-destinations",
    };
    plugin.definition(defNode, {
      fileURL: pathToFileURL(destinationsFile),
      setField(n, _k, value) {
        n.url = value;
      },
    });
    assert.equal(defNode.url, expected);
  }
});

test("docsLinks rejects dead reference definitions and dead anchors", () => {
  const plugin = setupPlugin(true);
  assert.ok(typeof plugin.definition === "function");

  assert.throws(
    () =>
      plugin.definition?.(
        { type: "definition", url: path.join(".", "missing.md") },
        {
          fileURL: pathToFileURL(destinationsFile),
          setField() {},
        },
      ),
    /dead internal link/,
  );

  assert.throws(
    () =>
      plugin.definition?.(
        { type: "definition", url: "../reference/known-limitations.md#does-not-exist" },
        {
          fileURL: pathToFileURL(destinationsFile),
          setField() {},
        },
      ),
    /dead internal anchor/,
  );
});

test("docsLinks resolves German docs within de/ and rejects cross-locale links", () => {
  for (const [offline, expected] of [
    [false, "/kestic/de/docs/reference/known-limitations/#append-only-destinations"],
    [true, "../../reference/known-limitations/index.html#append-only-destinations"],
  ] as const) {
    const plugin = setupPlugin(offline);
    const linkNode: UrlNode = {
      type: "link",
      url: "../reference/known-limitations.md#append-only-destinations",
    };
    plugin.link?.(linkNode, {
      fileURL: pathToFileURL(deDestinationsFile),
      setField(n, _k, value) {
        n.url = value;
      },
    });
    assert.equal(linkNode.url, expected);
  }

  const onlinePlugin = setupPlugin(false);
  assert.throws(
    () =>
      onlinePlugin.link?.(
        { type: "link", url: "../../guides/destinations.md" },
        {
          fileURL: pathToFileURL(deDestinationsFile),
          setField() {},
        },
      ),
    /escapes de\/ docs root/,
  );
  assert.throws(
    () =>
      onlinePlugin.link?.(
        { type: "link", url: "../de/guides/destinations.md" },
        {
          fileURL: pathToFileURL(destinationsFile),
          setField() {},
        },
      ),
    /must not cross into de\//,
  );

  // Negative cases: dead same-page #anchor, empty fragment on .md, and escaping EN docs root.
  assert.throws(
    () =>
      onlinePlugin.link?.(
        { type: "link", url: "#no-such-heading" },
        {
          fileURL: pathToFileURL(destinationsFile),
          setField() {},
        },
      ),
    /dead internal anchor '#no-such-heading'/,
  );
  assert.throws(
    () =>
      onlinePlugin.link?.(
        { type: "link", url: "../faq.md#" },
        {
          fileURL: pathToFileURL(destinationsFile),
          setField() {},
        },
      ),
    /dead internal anchor/,
  );
  assert.throws(
    () =>
      onlinePlugin.link?.(
        { type: "link", url: "../../../README.md" },
        {
          fileURL: pathToFileURL(destinationsFile),
          setField() {},
        },
      ),
    /escapes\s+docs root/,
  );

  // External links pass through untouched.
  const extNode: UrlNode = { type: "link", url: "https://restic.net" };
  onlinePlugin.link?.(extNode, {
    fileURL: pathToFileURL(destinationsFile),
    setField(n, _k, value) {
      n.url = value;
    },
  });
  assert.equal(extNode.url, "https://restic.net");
});

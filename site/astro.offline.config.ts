// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

import { fileURLToPath } from "node:url";
import { defineConfig } from "astro/config";
import docsLinks from "./src/integrations/docs-links.ts";
import docsOffline from "./src/integrations/docs-offline.ts";

const repoRoot = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  site: "https://swissbite.github.io",
  base: "/",
  outDir: "./dist-offline",
  output: "static",
  trailingSlash: "ignore",
  i18n: {
    defaultLocale: "en",
    locales: ["en", "de", "de-ch"],
    routing: {
      prefixDefaultLocale: false,
    },
  },
  build: {
    inlineStylesheets: "always",
  },
  integrations: [docsLinks({ offline: true }), docsOffline()],
  vite: {
    server: {
      fs: { allow: [repoRoot] },
    },
  },
});

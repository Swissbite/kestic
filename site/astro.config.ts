// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

import { fileURLToPath } from "node:url";
import { defineConfig } from "astro/config";
import docsLinks from "./src/integrations/docs-links.ts";
import screenshots from "./src/integrations/screenshots.ts";
import siteI18nVerify from "./src/integrations/site-i18n-verify.ts";

const repoRoot = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  site: "https://swissbite.github.io",
  base: "/kestic",
  output: "static",
  trailingSlash: "ignore",
  i18n: {
    defaultLocale: "en",
    locales: ["en", "de", "de-ch"],
    routing: {
      prefixDefaultLocale: false,
    },
  },
  // The site is a single page, so a separate stylesheet brings no caching
  // gain and only delays the first paint by one more request.
  build: {
    inlineStylesheets: "always",
  },
  integrations: [screenshots(), docsLinks(), siteI18nVerify()],
  vite: {
    server: {
      // The app icon is imported from packaging/ (single source).
      fs: { allow: [repoRoot] },
    },
  },
});

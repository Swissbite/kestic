// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { collectDocOutline } from "../docs-markdown.ts";
import { compileDocsNavScript } from "./compile-docs-nav.ts";

class MockClassList {
  private readonly items = new Set<string>();
  add(...tokens: string[]): void {
    for (const t of tokens) this.items.add(t);
  }
  remove(...tokens: string[]): void {
    for (const t of tokens) this.items.delete(t);
  }
  contains(token: string): boolean {
    return this.items.has(token);
  }
}

class MockElement {
  readonly tagName: string;
  readonly classList = new MockClassList();
  readonly style: Record<string, string> = {};
  readonly dataset: Record<string, string> = {};
  readonly attrs = new Map<string, string>();
  readonly listeners = new Map<string, Array<(e: unknown) => void>>();
  children: MockElement[] = [];
  parent: MockElement | null = null;
  id = "";
  scrollHeight = 120;
  clientHeight = 120;
  scrollTop = 0;
  offsetHeight = 120;
  hidden = false;
  textContent = "";

  constructor(tagName: string, attrs: Record<string, string> = {}) {
    this.tagName = tagName.toUpperCase();
    for (const [k, v] of Object.entries(attrs)) {
      this.setAttribute(k, v);
    }
  }

  get href(): string {
    return this.attrs.get("href") ?? "";
  }

  get open(): boolean {
    return this.hasAttribute("open");
  }

  set open(value: boolean) {
    if (value) {
      this.setAttribute("open", "");
    } else {
      this.removeAttribute("open");
    }
  }

  get isConnected(): boolean {
    let cur: MockElement | null = this;
    while (cur.parent !== null) cur = cur.parent;
    return cur.tagName === "HTML" || cur.id === "root";
  }

  append(...nodes: MockElement[]): void {
    for (const n of nodes) {
      n.parent = this;
      this.children.push(n);
    }
  }

  remove(): void {
    if (this.parent === null) return;
    this.parent.children = this.parent.children.filter((c) => c !== this);
    this.parent = null;
  }

  replaceWith(node: MockElement): void {
    if (this.parent === null) return;
    const idx = this.parent.children.indexOf(this);
    if (idx >= 0) {
      node.parent = this.parent;
      this.parent.children[idx] = node;
      this.parent = null;
    }
  }

  insertAdjacentElement(pos: string, el: MockElement): void {
    if (pos !== "afterend" || this.parent === null) return;
    const idx = this.parent.children.indexOf(this);
    el.parent = this.parent;
    this.parent.children.splice(idx + 1, 0, el);
  }

  setAttribute(k: string, v: string): void {
    this.attrs.set(k, v);
    if (k === "id") this.id = v;
    if (k === "class") {
      for (const token of v.split(/\s+/).filter(Boolean)) {
        this.classList.add(token);
      }
    }
  }

  getAttribute(k: string): string | null {
    return this.attrs.get(k) ?? null;
  }

  removeAttribute(k: string): void {
    this.attrs.delete(k);
  }

  hasAttribute(k: string): boolean {
    return this.attrs.has(k);
  }

  addEventListener(type: string, fn: (e: unknown) => void): void {
    const list = this.listeners.get(type) ?? [];
    list.push(fn);
    this.listeners.set(type, list);
  }

  removeEventListener(type: string, fn: (e: unknown) => void): void {
    const list = this.listeners.get(type) ?? [];
    this.listeners.set(type, list.filter((f) => f !== fn));
  }

  dispatch(type: string, event: Record<string, unknown>): void {
    for (const fn of this.listeners.get(type) ?? []) {
      fn(event);
    }
  }

  contains(other: MockElement | null): boolean {
    let cur = other;
    while (cur !== null) {
      if (cur === this) return true;
      cur = cur.parent;
    }
    return false;
  }

  matchesSelector(sel: string): boolean {
    if (sel === "#main") return this.id === "main";
    if (sel === ".sidebar") return this.attrs.get("class")?.split(" ").includes("sidebar") ?? false;
    if (sel === ".sidebar-drawer") {
      return this.attrs.get("class")?.split(" ").includes("sidebar-drawer") ?? false;
    }
    if (sel === ".page-toc" || sel === "aside.page-toc") {
      return this.attrs.get("class")?.split(" ").includes("page-toc") ?? false;
    }
    if (sel === ".page-toc-drawer") {
      return this.attrs.get("class")?.split(" ").includes("page-toc-drawer") ?? false;
    }
    if (sel === ".page-toc-heading") {
      return this.attrs.get("class")?.split(" ").includes("page-toc-heading") ?? false;
    }
    if (sel === ".page-toc-list" || sel === "ul.page-toc-list") {
      return this.attrs.get("class")?.split(" ").includes("page-toc-list") ?? false;
    }
    if (sel === "[data-theme-toggle]") {
      return this.attrs.has("data-theme-toggle") || "themeToggle" in this.dataset;
    }
    if (sel === "[data-theme-label]") {
      return this.attrs.has("data-theme-label") || "themeLabel" in this.dataset;
    }
    if (sel === "a[href]") return this.tagName === "A" && this.attrs.has("href");
    if (sel === ".topbar a.brand[href]") {
      return (
        this.tagName === "A" &&
        this.attrs.has("href") &&
        (this.attrs.get("class")?.split(" ").includes("brand") ?? false) &&
        this.closest(".topbar") !== null
      );
    }
    if (sel === ".lang-switcher") {
      return this.attrs.get("class")?.split(" ").includes("lang-switcher") ?? false;
    }
    if (sel === ".lang-switcher a[data-lang-choice]") {
      return (
        this.tagName === "A" &&
        "langChoice" in this.dataset &&
        this.closest(".lang-switcher") !== null
      );
    }
    if (sel === ".topbar .lang-switcher a[href]") {
      return (
        this.tagName === "A" &&
        this.attrs.has("href") &&
        this.closest(".lang-switcher") !== null &&
        this.closest(".topbar") !== null
      );
    }
    if (sel === ".topbar") return this.attrs.get("class")?.split(" ").includes("topbar") ?? false;
    if (sel === "a[aria-current='page']") {
      return this.tagName === "A" && this.attrs.get("aria-current") === "page";
    }
    if (sel === ".page-toc-list a[href^='#']") {
      return (
        this.tagName === "A" &&
        (this.attrs.get("href")?.startsWith("#") ?? false) &&
        this.closest(".page-toc-list") !== null
      );
    }
    if (sel === ".nav-group > ul > li > a[href]") {
      return (
        this.tagName === "A" &&
        this.attrs.has("href") &&
        this.parent?.tagName === "LI" &&
        this.parent.parent?.tagName === "UL" &&
        (this.parent.parent.parent?.attrs.get("class")?.includes("nav-group") ?? false)
      );
    }
    return false;
  }

  closest(sel: string): MockElement | null {
    let cur: MockElement | null = this;
    while (cur !== null) {
      if (cur.matchesSelector(sel)) return cur;
      cur = cur.parent;
    }
    return null;
  }

  querySelectorAll(sel: string): MockElement[] {
    const out: MockElement[] = [];
    const walk = (n: MockElement): void => {
      for (const c of n.children) {
        if (c.matchesSelector(sel)) out.push(c);
        walk(c);
      }
    };
    walk(this);
    return out;
  }

  querySelector(sel: string): MockElement | null {
    return this.querySelectorAll(sel)[0] ?? null;
  }

  getElementById(id: string): MockElement | null {
    const walk = (n: MockElement): MockElement | null => {
      for (const c of n.children) {
        if (c.id === id) return c;
        const found = walk(c);
        if (found !== null) return found;
      }
      return null;
    };
    return walk(this);
  }

  getBoundingClientRect(): { top: number; bottom: number; height: number } {
    const idx = this.parent?.children.indexOf(this) ?? 0;
    const top = 40 + Math.max(0, idx) * 360;
    return { top, bottom: top + 30, height: 30 };
  }

  scrollIntoView(): void {}
}

function buildPageDom(opts: {
  activeIdx: number;
  links: readonly string[];
  headings: readonly string[];
  brandHref?: string;
  langHrefs?: readonly string[];
}): {
  html: MockElement;
  sidebar: MockElement;
  main: MockElement;
  pageToc: MockElement | null;
  brand: MockElement;
  langLinks: MockElement[];
  pageLinks: MockElement[];
} {
  const html = new MockElement("html");
  const body = new MockElement("body");
  const topbar = new MockElement("header", { class: "topbar" });
  const brand = new MockElement("a", {
    class: "brand",
    href: opts.brandHref ?? opts.links[0] ?? "index.html",
  });
  const langSwitcher = new MockElement("nav", { class: "lang-switcher" });
  const langLinks: MockElement[] = [];
  for (const href of opts.langHrefs ?? []) {
    const langLink = new MockElement("a", { href });
    langSwitcher.append(langLink);
    langLinks.push(langLink);
  }
  topbar.append(brand, langSwitcher);
  const sidebar = new MockElement("nav", { class: "sidebar" });
  const sidebarDrawer = new MockElement("details", { class: "sidebar-drawer", open: "" });
  const group = new MockElement("div", { class: "nav-group" });
  const ul = new MockElement("ul");
  const pageLinks: MockElement[] = [];

  for (let i = 0; i < opts.links.length; i += 1) {
    const li = new MockElement("li");
    const a = new MockElement("a", {
      href: opts.links[i] ?? "",
      ...(i === opts.activeIdx ? { "aria-current": "page" } : {}),
    });
    li.append(a);
    ul.append(li);
    pageLinks.push(a);
  }
  group.append(ul);
  sidebarDrawer.append(group);
  sidebar.append(sidebarDrawer);

  const main = new MockElement("main", { id: "main" });
  for (const h of opts.headings) {
    main.append(new MockElement("h2", { id: h }));
  }

  let pageToc: MockElement | null = null;
  if (opts.headings.length > 0) {
    pageToc = new MockElement("aside", { class: "page-toc", "aria-label": "On this page" });
    const drawer = new MockElement("details", { class: "page-toc-drawer", open: "" });
    const summary = new MockElement("summary", { class: "page-toc-heading" });
    summary.textContent = "On this page";
    const tocList = new MockElement("ul", { class: "page-toc-list" });
    for (const h of opts.headings) {
      const tocLi = new MockElement("li");
      tocLi.append(new MockElement("a", { href: `#${h}` }));
      tocList.append(tocLi);
    }
    drawer.append(summary, tocList);
    pageToc.append(drawer);
    body.append(topbar, sidebar, main, pageToc);
  } else {
    body.append(topbar, sidebar, main);
  }
  html.append(body);
  return { html, sidebar, main, pageToc, brand, langLinks, pageLinks };
}

test("docs-nav restores #main and .page-toc on pageshow after file:// click", async () => {
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "guides/first-backup/index.html"],
    headings: ["intro"],
  });
  const winListeners = new Map<string, Array<(e: unknown) => void>>();
  let assignedUrl = "";

  const sandbox: Record<string, unknown> = {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Kestic Handbook",
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      addEventListener: () => {},
    },
    window: {
      location: {
        protocol: "file:",
        href: "file:///usr/share/doc/kestic/html/index.html",
        pathname: "/usr/share/doc/kestic/html/index.html",
        hash: "",
        search: "",
        assign: (u: string) => {
          assignedUrl = u;
        },
      },
      history: { state: null, pushState: () => {}, replaceState: () => {} },
      scrollY: 0,
      innerHeight: 800,
      matchMedia: () => ({ matches: false }),
      requestAnimationFrame: (cb: () => void) => cb(),
      setTimeout,
      clearTimeout,
      scrollTo: () => {},
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = winListeners.get(t) ?? [];
        list.push(fn);
        winListeners.set(t, list);
      },
    },
  };
  sandbox["window"] = Object.assign(sandbox["window"] as object, {
    localStorage: undefined,
    sessionStorage: undefined,
  });

  vm.runInNewContext(compileDocsNavScript(), sandbox);

  const secondLink = dom.pageLinks[1];
  assert.ok(secondLink !== undefined);
  const fileClick = {
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    target: secondLink,
    preventDefault() {
      fileClick.defaultPrevented = true;
    },
  };
  dom.sidebar.dispatch("click", fileClick);

  await new Promise((r) => setTimeout(r, 260));
  assert.equal(assignedUrl, "file:///usr/share/doc/kestic/html/guides/first-backup/index.html");
  assert.equal(dom.main.classList.contains("is-leaving"), true);
  assert.equal(dom.pageToc?.classList.contains("is-leaving"), true);

  for (const fn of winListeners.get("pageshow") ?? []) {
    fn({ persisted: true });
  }
  assert.equal(dom.main.classList.contains("is-leaving"), false);
  assert.equal(dom.pageToc?.classList.contains("is-leaving"), false);
  assert.ok(dom.html.querySelector(".page-toc-list") !== null);
});

test("docs-nav swapPage uses instant scroll and refreshes depth-relative hrefs over HTTP", async () => {
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "guides/first-backup/index.html", "troubleshooting/index.html"],
    headings: ["overview"],
    brandHref: "index.html",
    langHrefs: ["/kestic/docs/", "/kestic/de/docs/", "/kestic/de-ch/docs/"],
  });
  const docListeners = new Map<string, Array<(e: unknown) => void>>();
  const winListeners = new Map<string, Array<(e: unknown) => void>>();
  const scrollCalls: Array<{ top: number; behavior: string }> = [];
  const winObj: Record<string, unknown> = {
    location: {
      protocol: "http:",
      origin: "http://127.0.0.1:8080",
      href: "http://127.0.0.1:8080/index.html",
      pathname: "/index.html",
      hash: "",
      search: "",
      assign: () => {},
    },
    history: {
      state: null,
      pushState: (_s: unknown, _t: string, url: string) => {
        const parsed = new URL(url, "http://127.0.0.1:8080/");
        const loc = winObj["location"] as Record<string, string>;
        loc["href"] = parsed.href;
        loc["pathname"] = parsed.pathname;
        loc["hash"] = parsed.hash;
      },
      replaceState: () => {},
    },
    scrollY: 1800,
    innerHeight: 800,
    matchMedia: () => ({ matches: false }),
    requestAnimationFrame: (cb: () => void) => cb(),
    setTimeout,
    clearTimeout,
    scrollTo: (opts: { top: number; behavior: string }) => {
      scrollCalls.push(opts);
      winObj["scrollY"] = opts.top;
    },
    addEventListener: (t: string, fn: (e: unknown) => void) => {
      const list = winListeners.get(t) ?? [];
      list.push(fn);
      winListeners.set(t, list);
    },
  };

  const depth2Dom = buildPageDom({
    activeIdx: 1,
    links: ["../../index.html", "../../guides/first-backup/index.html", "../../troubleshooting/index.html"],
    headings: ["step-1", "step-2"],
    brandHref: "../../index.html",
    langHrefs: [
      "/kestic/docs/guides/first-backup/",
      "/kestic/de/docs/guides/first-backup/",
      "/kestic/de-ch/docs/guides/first-backup/",
    ],
  });
  const depth0Dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "guides/first-backup/index.html", "troubleshooting/index.html"],
    headings: ["overview"],
    brandHref: "index.html",
    langHrefs: ["/kestic/docs/", "/kestic/de/docs/", "/kestic/de-ch/docs/"],
  });

  const fetchedUrls: string[] = [];
  const sandbox: Record<string, unknown> = {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    fetch: async (url: string) => {
      fetchedUrls.push(url);
      return { ok: true, text: async () => url };
    },
    DOMParser: class {
      parseFromString(htmlText: string): unknown {
        const parsedDom = htmlText.includes("/guides/first-backup/") ? depth2Dom : depth0Dom;
        return {
          title: htmlText.includes("/guides/first-backup/") ? "First backup" : "Kestic Handbook",
          getElementById: (id: string) => parsedDom.html.getElementById(id),
          querySelector: (s: string) => parsedDom.html.querySelector(s),
          querySelectorAll: (s: string) => parsedDom.html.querySelectorAll(s),
        };
      }
    },
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Kestic Handbook",
      importNode: (node: MockElement) => node,
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = docListeners.get(t) ?? [];
        list.push(fn);
        docListeners.set(t, list);
      },
    },
    window: winObj,
  };

  vm.runInNewContext(compileDocsNavScript(), sandbox);

  const targetLink = dom.pageLinks[1];
  assert.ok(targetLink !== undefined);
  const httpClick = {
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    target: targetLink,
    preventDefault() {
      httpClick.defaultPrevented = true;
    },
  };
  for (const fn of docListeners.get("click") ?? []) {
    fn(httpClick);
  }

  await new Promise((r) => setTimeout(r, 260));
  assert.equal(scrollCalls.length, 1);
  assert.equal(scrollCalls[0]?.top, 0);
  assert.equal(scrollCalls[0]?.behavior, "instant");
  assert.equal(dom.brand.getAttribute("href"), "../../index.html");
  assert.equal(dom.langLinks[0]?.getAttribute("href"), "/kestic/docs/guides/first-backup/");
  assert.equal(dom.langLinks[1]?.getAttribute("href"), "/kestic/de/docs/guides/first-backup/");
  assert.equal(dom.langLinks[2]?.getAttribute("href"), "/kestic/de-ch/docs/guides/first-backup/");
  assert.equal(dom.pageLinks[2]?.getAttribute("href"), "../../troubleshooting/index.html");
  assert.equal(dom.sidebar.querySelector(".page-toc-list"), null);
  const tocLinks = dom.html.querySelectorAll(".page-toc-list a[href^='#']");
  assert.equal(tocLinks.length, 2);
  assert.equal(tocLinks[0]?.getAttribute("href"), "#step-1");
  assert.equal(tocLinks[0]?.getAttribute("aria-current"), "location");

  // Simulate Browser Back from depth 2 to depth 0 via popstate: relative ../../ hrefs must resolve
  // against currentPageHref (depth 2), not the already-changed window.location.href (depth 0).
  const loc = winObj["location"] as Record<string, string>;
  loc["href"] = "http://127.0.0.1:8080/index.html";
  loc["pathname"] = "/index.html";
  loc["hash"] = "";
  for (const fn of winListeners.get("popstate") ?? []) {
    fn({});
  }
  await new Promise((r) => setTimeout(r, 260));
  assert.equal(fetchedUrls.length, 2);
  assert.equal(dom.brand.getAttribute("href"), "index.html");
  assert.equal(dom.pageLinks[2]?.getAttribute("href"), "troubleshooting/index.html");
  const backTocLinks = dom.html.querySelectorAll(".page-toc-list a[href^='#']");
  assert.equal(backTocLinks.length, 1);
  assert.equal(backTocLinks[0]?.getAttribute("href"), "#overview");
});

test("docs-nav updates aria-current='location' in .page-toc on scroll and anchor click", () => {
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html"],
    headings: ["sec-1", "sec-2", "sec-3"],
  });
  const docListeners = new Map<string, Array<(e: unknown) => void>>();
  const winListeners = new Map<string, Array<(e: unknown) => void>>();

  const h1 = dom.main.getElementById("sec-1");
  const h2 = dom.main.getElementById("sec-2");
  const h3 = dom.main.getElementById("sec-3");
  assert.ok(h1 !== null && h2 !== null && h3 !== null);

  let top1 = 40;
  let top2 = 400;
  let top3 = 800;
  h1.getBoundingClientRect = () => ({ top: top1, bottom: top1 + 30, height: 30 });
  h2.getBoundingClientRect = () => ({ top: top2, bottom: top2 + 30, height: 30 });
  h3.getBoundingClientRect = () => ({ top: top3, bottom: top3 + 30, height: 30 });

  const loc: Record<string, string> = {
    protocol: "https:",
    origin: "https://example.org",
    href: "https://example.org/index.html",
    pathname: "/index.html",
    hash: "",
    search: "",
  };
  const sandbox: Record<string, unknown> = {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Kestic Handbook",
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = docListeners.get(t) ?? [];
        list.push(fn);
        docListeners.set(t, list);
      },
    },
    window: {
      location: loc,
      history: {
        state: null,
        pushState: (_s: unknown, _t: string, url: string) => {
          loc["hash"] = url;
        },
        replaceState: () => {},
      },
      scrollY: 0,
      innerHeight: 800,
      matchMedia: () => ({ matches: false }),
      requestAnimationFrame: (cb: () => void) => cb(),
      setTimeout,
      clearTimeout,
      scrollTo: () => {},
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = winListeners.get(t) ?? [];
        list.push(fn);
        winListeners.set(t, list);
      },
    },
  };

  vm.runInNewContext(compileDocsNavScript(), sandbox);

  const tocLinks = dom.html.querySelectorAll(".page-toc-list a[href^='#']");
  assert.equal(tocLinks.length, 3);
  assert.equal(tocLinks[0]?.getAttribute("aria-current"), "location");

  // Scroll down so sec-2 is above threshold and sec-3 is below.
  top1 = -300;
  top2 = 60;
  top3 = 500;
  for (const fn of winListeners.get("scroll") ?? []) {
    fn({});
  }
  assert.equal(tocLinks[0]?.getAttribute("aria-current"), null);
  assert.equal(tocLinks[1]?.getAttribute("aria-current"), "location");
  assert.equal(tocLinks[2]?.getAttribute("aria-current"), null);

  // Click #sec-3 in the right-hand TOC.
  const sec3Link = tocLinks[2];
  assert.ok(sec3Link !== undefined);
  const clickEvent = {
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    target: sec3Link,
    preventDefault() {
      clickEvent.defaultPrevented = true;
    },
  };
  for (const fn of docListeners.get("click") ?? []) {
    fn(clickEvent);
  }
  assert.equal(clickEvent.defaultPrevented, true);
  assert.equal(tocLinks[1]?.getAttribute("aria-current"), null);
  assert.equal(tocLinks[2]?.getAttribute("aria-current"), "location");
  assert.equal(loc["hash"], "#sec-3");
});

test("collectDocOutline returns H2-only headings and excludes H1 and H3-H6", () => {
  const md = [
    "# Page Title",
    "",
    "## First Section",
    "### Nested Subsection",
    "#### Deep Heading",
    "## Second Section",
  ].join("\n");
  const outline = collectDocOutline(md);
  assert.deepEqual(
    outline.h2Headings.map((h) => h.id),
    ["first-section", "second-section"],
  );
  assert.equal(outline.anchors.has("nested-subsection"), true);
});

test("docs-nav keeps .page-toc-drawer open and skips summary tab order at >= 1180px", () => {
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html"],
    headings: ["intro"],
  });
  const docListeners = new Map<string, Array<{ fn: (e: unknown) => void; capture: boolean }>>();
  const winListeners = new Map<string, Array<(e: unknown) => void>>();
  let isWide = false;

  const sandbox: Record<string, unknown> = {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Kestic Handbook",
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      addEventListener: (t: string, fn: (e: unknown) => void, capture = false) => {
        const list = docListeners.get(t) ?? [];
        list.push({ fn, capture: Boolean(capture) });
        docListeners.set(t, list);
      },
    },
    window: {
      location: {
        protocol: "https:",
        origin: "https://example.org",
        href: "https://example.org/index.html",
        pathname: "/index.html",
        hash: "",
        search: "",
      },
      history: { state: null, pushState: () => {}, replaceState: () => {} },
      scrollY: 0,
      innerHeight: 900,
      matchMedia: (query: string) => ({
        get matches() {
          return query === "(min-width: 1180px)" ? isWide : false;
        },
      }),
      requestAnimationFrame: (cb: () => void) => cb(),
      setTimeout,
      clearTimeout,
      scrollTo: () => {},
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = winListeners.get(t) ?? [];
        list.push(fn);
        winListeners.set(t, list);
      },
    },
  };

  vm.runInNewContext(compileDocsNavScript(), sandbox);

  const drawer = dom.html.querySelector(".page-toc-drawer");
  const heading = dom.html.querySelector(".page-toc-heading");
  assert.ok(drawer !== null && heading !== null);

  // On narrow viewport, user can collapse the drawer and summary is in tab order.
  assert.equal(heading.getAttribute("tabindex"), null);
  drawer.open = false;

  // Resizing to >= 1180px re-opens the drawer and removes summary from tab order.
  isWide = true;
  for (const fn of winListeners.get("resize") ?? []) {
    fn({});
  }
  assert.equal(drawer.open, true);
  assert.equal(heading.getAttribute("tabindex"), "-1");

  // A toggle event trying to close the drawer at >= 1180px is immediately reverted (and uses capture).
  const toggleEntries = docListeners.get("toggle") ?? [];
  assert.equal(toggleEntries.some((entry) => entry.capture), true);
  drawer.open = false;
  for (const entry of toggleEntries) {
    entry.fn({ target: drawer });
  }
  assert.equal(drawer.open, true);

  // Resizing back below 1180px restores summary tab order.
  isWide = false;
  for (const fn of winListeners.get("resize") ?? []) {
    fn({});
  }
  assert.equal(heading.getAttribute("tabindex"), null);
});

test("docs-nav swapPage removes .page-toc when target has no headings and restores it on back", async () => {
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "empty/index.html"],
    headings: ["intro"],
  });
  const docListeners = new Map<string, Array<(e: unknown) => void>>();
  const winListeners = new Map<string, Array<(e: unknown) => void>>();
  const winObj: Record<string, unknown> = {
    location: {
      protocol: "http:",
      origin: "http://127.0.0.1:8080",
      href: "http://127.0.0.1:8080/index.html",
      pathname: "/index.html",
      hash: "",
      search: "",
    },
    history: {
      state: null,
      pushState: (_s: unknown, _t: string, url: string) => {
        const parsed = new URL(url, "http://127.0.0.1:8080/");
        const loc = winObj["location"] as Record<string, string>;
        loc["href"] = parsed.href;
        loc["pathname"] = parsed.pathname;
      },
      replaceState: () => {},
    },
    scrollY: 0,
    innerHeight: 800,
    matchMedia: () => ({ matches: false }),
    requestAnimationFrame: (cb: () => void) => cb(),
    setTimeout,
    clearTimeout,
    scrollTo: () => {},
    addEventListener: (t: string, fn: (e: unknown) => void) => {
      const list = winListeners.get(t) ?? [];
      list.push(fn);
      winListeners.set(t, list);
    },
  };

  const emptyDom = buildPageDom({
    activeIdx: 1,
    links: ["../index.html", "../empty/index.html"],
    headings: [],
  });
  const homeDom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "empty/index.html"],
    headings: ["intro"],
  });

  const sandbox: Record<string, unknown> = {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    fetch: async (url: string) => ({ ok: true, text: async () => url }),
    DOMParser: class {
      parseFromString(htmlText: string): unknown {
        const parsedDom = htmlText.includes("/empty/") ? emptyDom : homeDom;
        return {
          title: htmlText.includes("/empty/") ? "Empty" : "Home",
          getElementById: (id: string) => parsedDom.html.getElementById(id),
          querySelector: (s: string) => parsedDom.html.querySelector(s),
          querySelectorAll: (s: string) => parsedDom.html.querySelectorAll(s),
        };
      }
    },
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Home",
      importNode: (node: MockElement) => node,
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = docListeners.get(t) ?? [];
        list.push(fn);
        docListeners.set(t, list);
      },
    },
    window: winObj,
  };

  vm.runInNewContext(compileDocsNavScript(), sandbox);
  assert.ok(dom.html.querySelector(".page-toc") !== null);

  const emptyLink = dom.pageLinks[1];
  assert.ok(emptyLink !== undefined);
  for (const fn of docListeners.get("click") ?? []) {
    fn({
      button: 0,
      metaKey: false,
      ctrlKey: false,
      shiftKey: false,
      altKey: false,
      defaultPrevented: false,
      target: emptyLink,
      preventDefault() {},
    });
  }
  await new Promise((r) => setTimeout(r, 200));
  assert.equal(dom.html.querySelector(".page-toc"), null);

  const loc = winObj["location"] as Record<string, string>;
  loc["href"] = "http://127.0.0.1:8080/index.html";
  loc["pathname"] = "/index.html";
  for (const fn of winListeners.get("popstate") ?? []) {
    fn({});
  }
  await new Promise((r) => setTimeout(r, 200));
  assert.ok(dom.html.querySelector(".page-toc") !== null);
  assert.equal(dom.html.querySelectorAll(".page-toc-list a[href^='#']").length, 1);
});

test("docs-nav closes .sidebar-drawer on init at <= 820px and keeps it open at >= 821px", () => {
  const runInit = (isMobile: boolean): boolean => {
    const dom = buildPageDom({
      activeIdx: 0,
      links: ["index.html", "guides/first-backup/index.html"],
      headings: ["intro"],
    });
    const sandbox: Record<string, unknown> = {
      URL,
      Promise,
      Map,
      Set,
      Number,
      String,
      Element: MockElement,
      document: {
        documentElement: dom.html,
        readyState: "complete",
        title: "Kestic Handbook",
        querySelector: (s: string) => dom.html.querySelector(s),
        querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
        getElementById: (id: string) => dom.html.getElementById(id),
        addEventListener: () => {},
      },
      window: {
        location: {
          protocol: "https:",
          origin: "https://example.org",
          href: "https://example.org/index.html",
          pathname: "/index.html",
          hash: "",
          search: "",
        },
        history: { state: null, pushState: () => {}, replaceState: () => {} },
        scrollY: 0,
        innerHeight: 800,
        matchMedia: (query: string) => ({
          matches: query === "(max-width: 820px)" ? isMobile : false,
        }),
        requestAnimationFrame: (cb: () => void) => cb(),
        setTimeout,
        clearTimeout,
        scrollTo: () => {},
        addEventListener: () => {},
      },
    };
    vm.runInNewContext(compileDocsNavScript(), sandbox);
    const drawer = dom.html.querySelector(".sidebar-drawer");
    assert.ok(drawer !== null);
    return drawer.open;
  };

  assert.equal(runInit(true), false);
  assert.equal(runInit(false), true);
});

test("docs-nav collapses .sidebar-drawer after sidebar link click at <= 820px (http and offline)", async () => {
  // 1. HTTP soft navigation (swapPage + same-page click)
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "guides/first-backup/index.html"],
    headings: ["intro"],
  });
  const targetDom = buildPageDom({
    activeIdx: 1,
    links: ["../index.html", "index.html"],
    headings: ["step-1"],
  });
  const docListeners = new Map<string, Array<(e: unknown) => void>>();
  const winObj: Record<string, unknown> = {
    location: {
      protocol: "http:",
      origin: "http://127.0.0.1:8080",
      href: "http://127.0.0.1:8080/index.html",
      pathname: "/index.html",
      hash: "",
      search: "",
    },
    history: {
      state: null,
      pushState: (_s: unknown, _t: string, url: string) => {
        const loc = winObj["location"] as Record<string, string>;
        loc["href"] = new URL(url, loc["href"]).href;
        loc["pathname"] = new URL(loc["href"]).pathname;
      },
      replaceState: () => {},
    },
    scrollY: 0,
    innerHeight: 800,
    matchMedia: (query: string) => ({ matches: query === "(max-width: 820px)" }),
    requestAnimationFrame: (cb: () => void) => cb(),
    setTimeout,
    clearTimeout,
    scrollTo: () => {},
    addEventListener: () => {},
  };

  vm.runInNewContext(compileDocsNavScript(), {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    fetch: async (url: string) => ({ ok: true, text: async () => url }),
    DOMParser: class {
      parseFromString(): unknown {
        return {
          title: "First backup",
          getElementById: (id: string) => targetDom.html.getElementById(id),
          querySelector: (s: string) => targetDom.html.querySelector(s),
          querySelectorAll: (s: string) => targetDom.html.querySelectorAll(s),
        };
      }
    },
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Kestic Handbook",
      importNode: (node: MockElement) => node,
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = docListeners.get(t) ?? [];
        list.push(fn);
        docListeners.set(t, list);
      },
    },
    window: winObj,
  });

  const drawer = dom.html.querySelector(".sidebar-drawer");
  assert.ok(drawer !== null);
  assert.equal(drawer.open, false);

  // User opens the drawer, then taps a sidebar link to another page.
  drawer.open = true;
  const secondLink = dom.pageLinks[1];
  assert.ok(secondLink !== undefined);
  for (const fn of docListeners.get("click") ?? []) {
    fn({
      button: 0,
      metaKey: false,
      ctrlKey: false,
      shiftKey: false,
      altKey: false,
      defaultPrevented: false,
      target: secondLink,
      preventDefault() {},
    });
  }
  await new Promise((r) => setTimeout(r, 200));
  assert.equal(drawer.open, false);

  // User opens the drawer again and taps the current page link.
  drawer.open = true;
  for (const fn of docListeners.get("click") ?? []) {
    fn({
      button: 0,
      metaKey: false,
      ctrlKey: false,
      shiftKey: false,
      altKey: false,
      defaultPrevented: false,
      target: secondLink,
      preventDefault() {},
    });
  }
  assert.equal(drawer.open, false);

  // 2. Offline file:// navigation
  const offlineDom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "guides/first-backup/index.html"],
    headings: ["intro"],
  });
  let assignedHref = "";
  vm.runInNewContext(compileDocsNavScript(), {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    document: {
      documentElement: offlineDom.html,
      readyState: "complete",
      title: "Kestic Handbook",
      querySelector: (s: string) => offlineDom.html.querySelector(s),
      querySelectorAll: (s: string) => offlineDom.html.querySelectorAll(s),
      getElementById: (id: string) => offlineDom.html.getElementById(id),
      addEventListener: () => {},
    },
    window: {
      location: {
        protocol: "file:",
        origin: "null",
        href: "file:///docs/index.html",
        pathname: "/docs/index.html",
        hash: "",
        search: "",
        assign: (href: string) => {
          assignedHref = href;
        },
      },
      history: { state: null, pushState: () => {}, replaceState: () => {} },
      scrollY: 0,
      innerHeight: 800,
      matchMedia: (query: string) => ({ matches: query === "(max-width: 820px)" }),
      requestAnimationFrame: (cb: () => void) => cb(),
      setTimeout,
      clearTimeout,
      scrollTo: () => {},
      addEventListener: () => {},
    },
  });

  const offlineDrawer = offlineDom.html.querySelector(".sidebar-drawer");
  assert.ok(offlineDrawer !== null);
  assert.equal(offlineDrawer.open, false);
  offlineDrawer.open = true;

  const offlineLink = offlineDom.pageLinks[1];
  assert.ok(offlineLink !== undefined);
  offlineDom.sidebar.dispatch("click", {
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    target: offlineLink,
    preventDefault() {},
  });
  assert.equal(offlineDrawer.open, false);
  await new Promise((r) => setTimeout(r, 150));
  assert.equal(assignedHref, "file:///docs/guides/first-backup/index.html");
});

test("docs-nav uses localized theme toggle dataset labels when present", () => {
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html"],
    headings: ["intro"],
  });
  const toggleBtn = new MockElement("button", { "data-theme-toggle": "" });
  toggleBtn.dataset["themePrefix"] = "Design";
  toggleBtn.dataset["labelAuto"] = "Auto";
  toggleBtn.dataset["labelLight"] = "Hell";
  toggleBtn.dataset["labelDark"] = "Dunkel";
  toggleBtn.dataset["actionAuto"] = "Zu hellem Design wechseln";
  toggleBtn.dataset["actionLight"] = "Zu dunklem Design wechseln";
  toggleBtn.dataset["actionDark"] = "Zu Systemdesign wechseln";
  const toggleLabel = new MockElement("span", { "data-theme-label": "" });
  toggleBtn.append(toggleLabel);
  dom.html.querySelector(".topbar")?.append(toggleBtn);

  vm.runInNewContext(compileDocsNavScript(), {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Kestic-Handbuch",
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      addEventListener: () => {},
    },
    window: {
      location: {
        protocol: "https:",
        origin: "https://swissbite.github.io",
        href: "https://swissbite.github.io/kestic/de/docs/",
        pathname: "/kestic/de/docs/",
        hash: "",
        search: "",
      },
      history: { state: null, pushState: () => {}, replaceState: () => {} },
      scrollY: 0,
      innerHeight: 800,
      matchMedia: () => ({ matches: false }),
      requestAnimationFrame: (cb: () => void) => cb(),
      setTimeout,
      clearTimeout,
      scrollTo: () => {},
      addEventListener: () => {},
    },
  });

  assert.equal(toggleBtn.hidden, false);
  assert.equal(toggleLabel.textContent, "Auto");
  assert.equal(toggleBtn.getAttribute("aria-label"), "Design: Auto. Zu hellem Design wechseln");

  toggleBtn.dispatch("click", {});
  assert.equal(toggleLabel.textContent, "Hell");
  assert.equal(toggleBtn.getAttribute("aria-label"), "Design: Hell. Zu dunklem Design wechseln");
});

// AC-M9-217-4 (b): online language switcher writes kestic-lang; offline file:// leaves storage untouched.
test("AC-M9-217-4 (b): docs-nav persists kestic-lang on online language switcher click and not offline", () => {
  const runCase = (protocol: "https:" | "file:") => {
    const dom = buildPageDom({
      activeIdx: 0,
      links: ["index.html"],
      headings: ["intro"],
      langHrefs: ["/kestic/docs/", "/kestic/de/docs/", "/kestic/de-ch/docs/"],
    });
    const codes = ["en", "de", "de-ch"] as const;
    for (let i = 0; i < dom.langLinks.length; i += 1) {
      const code = codes[i];
      if (code !== undefined && dom.langLinks[i] !== undefined) {
        dom.langLinks[i]!.dataset["langChoice"] = code;
      }
    }
    const stored = new Map<string, string>();
    const docListeners = new Map<string, Array<(e: unknown) => void>>();
    vm.runInNewContext(compileDocsNavScript(), {
      URL,
      Promise,
      Map,
      Set,
      Number,
      String,
      Element: MockElement,
      document: {
        documentElement: dom.html,
        readyState: "complete",
        title: "Kestic Handbook",
        querySelector: (s: string) => dom.html.querySelector(s),
        querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
        getElementById: (id: string) => dom.html.getElementById(id),
        addEventListener: (t: string, fn: (e: unknown) => void) => {
          const list = docListeners.get(t) ?? [];
          list.push(fn);
          docListeners.set(t, list);
        },
      },
      window: {
        location: {
          protocol,
          origin: protocol === "https:" ? "https://swissbite.github.io" : "null",
          href: protocol === "https:" ? "https://swissbite.github.io/kestic/docs/" : "file:///tmp/index.html",
          pathname: "/kestic/docs/",
          hash: "",
          search: "",
        },
        localStorage: {
          getItem: (k: string) => stored.get(k) ?? null,
          setItem: (k: string, v: string) => {
            stored.set(k, v);
          },
          removeItem: (k: string) => {
            stored.delete(k);
          },
        },
        history: { state: null, pushState: () => {}, replaceState: () => {} },
        scrollY: 0,
        innerHeight: 800,
        matchMedia: () => ({ matches: false }),
        requestAnimationFrame: (cb: () => void) => cb(),
        setTimeout,
        clearTimeout,
        scrollTo: () => {},
        addEventListener: () => {},
      },
    });

    const chLink = dom.langLinks[2];
    assert.ok(chLink !== undefined);
    for (const fn of docListeners.get("click") ?? []) {
      fn({ button: 0, target: chLink, preventDefault() {} });
    }
    return stored.get("kestic-lang");
  };

  assert.equal(runCase("https:"), "de-ch");
  assert.equal(runCase("file:"), undefined);
});

test("docs-nav ignores modifier switcher clicks, handles swapPage fetch/DOM fallbacks, and survives storage errors", async () => {
  const dom = buildPageDom({
    activeIdx: 0,
    links: ["index.html", "guides/first-backup/index.html"],
    headings: ["intro"],
    langHrefs: ["/kestic/docs/", "/kestic/de/docs/", "/kestic/de-ch/docs/"],
  });
  for (const [idx, code] of (["en", "de", "de-ch"] as const).entries()) {
    if (dom.langLinks[idx] !== undefined) {
      dom.langLinks[idx]!.dataset["langChoice"] = code;
    }
  }
  let assignedHref = "";
  let fetchOk = false;
  let fetchBody = "<html><body><p>no main</p></body></html>";
  const docListeners = new Map<string, Array<(e: unknown) => void>>();
  vm.runInNewContext(compileDocsNavScript(), {
    URL,
    Promise,
    Map,
    Set,
    Number,
    String,
    Element: MockElement,
    DOMParser: class {
      parseFromString(html: string) {
        const hasMain = html.includes('id="main"');
        return {
          title: "Next",
          getElementById: (id: string) => (id === "main" && hasMain ? new MockElement("main", { id: "main" }) : null),
          querySelector: () => null,
          querySelectorAll: () => [],
        };
      }
    },
    fetch: async () => ({ ok: fetchOk, text: async () => fetchBody }),
    document: {
      documentElement: dom.html,
      readyState: "complete",
      title: "Kestic Handbook",
      querySelector: (s: string) => dom.html.querySelector(s),
      querySelectorAll: (s: string) => dom.html.querySelectorAll(s),
      getElementById: (id: string) => dom.html.getElementById(id),
      importNode: (n: MockElement) => n,
      addEventListener: (t: string, fn: (e: unknown) => void) => {
        const list = docListeners.get(t) ?? [];
        list.push(fn);
        docListeners.set(t, list);
      },
    },
    window: {
      location: {
        protocol: "https:",
        origin: "https://swissbite.github.io",
        href: "https://swissbite.github.io/kestic/docs/index.html",
        pathname: "/kestic/docs/index.html",
        hash: "",
        search: "",
        assign: (url: string) => {
          assignedHref = url;
        },
      },
      localStorage: {
        getItem() {
          throw new Error("SecurityError");
        },
        setItem() {
          throw new Error("QuotaExceededError");
        },
        removeItem() {
          throw new Error("SecurityError");
        },
      },
      history: { state: null, pushState: () => {}, replaceState: () => {} },
      scrollY: 0,
      innerHeight: 800,
      matchMedia: (q: string) => ({ matches: q === "(prefers-reduced-motion: reduce)" }),
      requestAnimationFrame: (cb: () => void) => cb(),
      setTimeout,
      clearTimeout,
      scrollTo: () => {},
      addEventListener: () => {},
    },
  });

  // Switcher click with ctrlKey or storage error does not throw.
  const chLink = dom.langLinks[2];
  assert.ok(chLink !== undefined);
  assert.doesNotThrow(() => {
    for (const fn of docListeners.get("click") ?? []) {
      fn({ button: 0, ctrlKey: true, target: chLink, preventDefault() {} });
      fn({ button: 0, target: chLink, preventDefault() {} });
    }
  });

  // swapPage falls back to location.assign when fetch fails (!ok).
  const targetLink = dom.pageLinks[1];
  assert.ok(targetLink !== undefined);
  for (const fn of docListeners.get("click") ?? []) {
    fn({ button: 0, target: targetLink, preventDefault() {} });
  }
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(assignedHref, "https://swissbite.github.io/kestic/docs/guides/first-backup/index.html");

  // swapPage falls back to location.assign when fetched HTML lacks #main.
  assignedHref = "";
  fetchOk = true;
  for (const fn of docListeners.get("click") ?? []) {
    fn({ button: 0, target: targetLink, preventDefault() {} });
  }
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(assignedHref, "https://swissbite.github.io/kestic/docs/guides/first-backup/index.html");
});

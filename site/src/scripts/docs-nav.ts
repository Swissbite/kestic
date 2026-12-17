// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Handbook client enhancements compiled at build time into a classic inline <script>
// (no ESM imports/exports, works identically over https:// and file://):
// 1. Theme toggle (auto -> light -> dark, persisted in localStorage)
// 2. Scrollspy + hash-locked active chapter highlight (aria-current="location")
// 3. Smooth .page-toc transitions and scrollTop preservation
// 4. Zero-flicker DOMParser + importNode soft navigation on http:/https: with file:// fallback

(() => {
  const docEl = document.documentElement;
  if (docEl.dataset["docsNavInit"] === "1") {
    return;
  }
  docEl.dataset["docsNavInit"] = "1";

  const THEME_KEY = "kestic-theme";
  const SCROLL_KEY = "kestic-docs-sidebar-scroll";
  const FADE_MS = 95;
  const reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
  const wideViewportQuery = window.matchMedia("(min-width: 1180px)");
  const mobileSidebarQuery = window.matchMedia("(max-width: 820px)");

  const prefersReducedMotion = (): boolean => reducedMotionQuery.matches;

  const isHttpProtocol = (): boolean =>
    window.location.protocol === "http:" || window.location.protocol === "https:";

  const safeLocalGet = (key: string): string | null => {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  };

  const safeLocalSet = (key: string, value: string | null): void => {
    try {
      if (value === null) {
        window.localStorage.removeItem(key);
      } else {
        window.localStorage.setItem(key, value);
      }
    } catch {
      // Storage blocked: the choice applies to the current view only.
    }
  };

  const safeSessionGet = (key: string): string | null => {
    try {
      return window.sessionStorage.getItem(key);
    } catch {
      return null;
    }
  };

  const safeSessionSet = (key: string, value: string | null): void => {
    try {
      if (value === null) {
        window.sessionStorage.removeItem(key);
      } else {
        window.sessionStorage.setItem(key, value);
      }
    } catch {
      // Session storage unavailable (e.g. strict file:// privacy settings).
    }
  };

  const initThemeToggle = (): void => {
    type Theme = "auto" | "light" | "dark";
    const order: readonly Theme[] = ["auto", "light", "dark"];

    const readTheme = (): Theme => {
      const value = safeLocalGet(THEME_KEY);
      return value === "light" || value === "dark" ? value : "auto";
    };

    const applyTheme = (theme: Theme): void => {
      if (theme === "auto") {
        delete docEl.dataset["theme"];
        safeLocalSet(THEME_KEY, null);
      } else {
        docEl.dataset["theme"] = theme;
        safeLocalSet(THEME_KEY, theme);
      }
    };

    for (const button of document.querySelectorAll<HTMLButtonElement>("[data-theme-toggle]")) {
      const label = button.querySelector<HTMLElement>("[data-theme-label]");
      const themePrefix = button.dataset["themePrefix"] ?? "Theme";
      const themeLabels: Record<Theme, string> = {
        auto: button.dataset["labelAuto"] ?? "auto",
        light: button.dataset["labelLight"] ?? "light",
        dark: button.dataset["labelDark"] ?? "dark",
      };
      const nextAction: Record<Theme, string> = {
        auto: button.dataset["actionAuto"] ?? "Switch to light theme",
        light: button.dataset["actionLight"] ?? "Switch to dark theme",
        dark: button.dataset["actionDark"] ?? "Switch to system theme",
      };
      let current = readTheme();
      const render = (): void => {
        const display = themeLabels[current];
        if (label !== null) {
          label.textContent = display;
        }
        const action = nextAction[current];
        button.setAttribute("aria-label", `${themePrefix}: ${display}. ${action}`);
        button.title = action;
      };
      render();
      button.hidden = false;
      button.addEventListener("click", () => {
        current = order[(order.indexOf(current) + 1) % order.length] ?? "auto";
        applyTheme(current);
        render();
      });
    }
  };

  const normalizePageKey = (url: URL): string => {
    const cleanPath = url.pathname.replace(/\/index\.html$/, "/");
    const withSlash = cleanPath.endsWith("/") ? cleanPath : `${cleanPath}/`;
    return `${url.origin}${withSlash}`;
  };

  const buildSidebarPageMap = (
    sidebar: HTMLElement,
    baseHref: string,
  ): Map<string, HTMLAnchorElement> => {
    const map = new Map<string, HTMLAnchorElement>();
    const links = sidebar.querySelectorAll<HTMLAnchorElement>(".nav-group > ul > li > a[href]");
    for (const link of links) {
      try {
        const url = new URL(link.getAttribute("href") ?? "", baseHref);
        map.set(normalizePageKey(url), link);
      } catch {
        // Ignore malformed links.
      }
    }
    return map;
  };

  const isUnmodifiedPrimaryClick = (event: MouseEvent): boolean =>
    event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey;

  const shouldInterceptLink = (link: HTMLAnchorElement, event: MouseEvent): boolean => {
    if (!isUnmodifiedPrimaryClick(event) || event.defaultPrevented) {
      return false;
    }
    const target = link.getAttribute("target");
    if (target !== null && target !== "" && target !== "_self") {
      return false;
    }
    return !link.hasAttribute("download");
  };

  const scrollContainerItemIntoView = (container: HTMLElement | null, link: HTMLElement): void => {
    if (container === null || container.scrollHeight <= container.clientHeight + 2) {
      return;
    }
    const containerRect = container.getBoundingClientRect();
    const linkRect = link.getBoundingClientRect();
    const pad = 12;
    if (linkRect.top < containerRect.top + pad) {
      container.scrollTop -= containerRect.top + pad - linkRect.top;
    } else if (linkRect.bottom > containerRect.bottom - pad) {
      container.scrollTop += linkRect.bottom - (containerRect.bottom - pad);
    }
  };

  const scrollTocItemIntoView = (link: HTMLElement): void => {
    const tocList = document.querySelector<HTMLElement>(".page-toc-list");
    if (tocList !== null && tocList.scrollHeight > tocList.clientHeight + 2) {
      scrollContainerItemIntoView(tocList, link);
      return;
    }
    scrollContainerItemIntoView(document.querySelector<HTMLElement>(".page-toc"), link);
  };

  const syncWidePageTocDrawer = (): void => {
    const drawer = document.querySelector<HTMLDetailsElement>(".page-toc-drawer");
    if (drawer === null) {
      return;
    }
    const heading = drawer.querySelector<HTMLElement>(".page-toc-heading");
    if (wideViewportQuery.matches) {
      drawer.open = true;
      heading?.setAttribute("tabindex", "-1");
    } else {
      heading?.removeAttribute("tabindex");
    }
  };

  const syncMobileSidebarDrawer = (collapseOnly = false): void => {
    const drawer = document.querySelector<HTMLDetailsElement>(".sidebar-drawer");
    if (drawer === null) {
      return;
    }
    if (mobileSidebarQuery.matches) {
      drawer.open = false;
    } else if (!collapseOnly) {
      drawer.open = true;
    }
  };

  const initDocsNav = (): void => {
    initThemeToggle();

    const sidebar = document.querySelector<HTMLElement>(".sidebar");
    if (sidebar === null) {
      return;
    }

    interface TocItem {
      readonly id: string;
      readonly link: HTMLAnchorElement;
      readonly heading: HTMLElement;
    }

    let tocItems: TocItem[] = [];
    let activeTocId = "";
    let lockedId: string | null = null;
    let scrollQueued = false;
    let navToken = 0;
    let currentPageHref = window.location.href;

    const prefetchCache = new Map<string, Promise<string | null>>();

    const decodeHashId = (hash: string): string | null => {
      if (!hash.startsWith("#") || hash.length <= 1) {
        return null;
      }
      try {
        return decodeURIComponent(hash.slice(1));
      } catch {
        return hash.slice(1);
      }
    };

    const setActiveToc = (id: string, ensureVisible: boolean): void => {
      if (id === activeTocId) {
        return;
      }
      activeTocId = id;
      for (const item of tocItems) {
        if (item.id === id) {
          item.link.setAttribute("aria-current", "location");
          if (ensureVisible) {
            scrollTocItemIntoView(item.link);
          }
        } else {
          item.link.removeAttribute("aria-current");
        }
      }
    };

    const collectTocItems = (): void => {
      tocItems = [];
      activeTocId = "";
      const main = document.getElementById("main");
      if (main === null) {
        return;
      }
      const links = document.querySelectorAll<HTMLAnchorElement>(".page-toc-list a[href^='#']");
      for (const link of links) {
        const id = decodeHashId(link.getAttribute("href") ?? "");
        if (id === null) {
          continue;
        }
        const target = document.getElementById(id);
        if (target !== null && main.contains(target)) {
          tocItems.push({ id, link, heading: target });
        }
      }
    };

    const computeScrollspyId = (): string => {
      const first = tocItems[0];
      if (first === undefined) {
        return "";
      }
      const atBottom =
        window.scrollY + window.innerHeight >= docEl.scrollHeight - 2 && window.scrollY > 0;
      if (atBottom) {
        return tocItems.at(-1)?.id ?? first.id;
      }
      const threshold = Math.min(120, window.innerHeight * 0.25);
      let current = first.id;
      for (const item of tocItems) {
        if (item.heading.getBoundingClientRect().top <= threshold) {
          current = item.id;
        } else {
          break;
        }
      }
      return current;
    };

    const updateActiveFromScroll = (): void => {
      if (tocItems.length === 0) {
        return;
      }
      if (lockedId !== null && tocItems.some((item) => item.id === lockedId)) {
        setActiveToc(lockedId, true);
        return;
      }
      setActiveToc(computeScrollspyId(), true);
    };

    const lockToHash = (hash: string): void => {
      const id = decodeHashId(hash);
      if (id !== null && tocItems.some((item) => item.id === id)) {
        lockedId = id;
        setActiveToc(id, true);
      } else {
        lockedId = null;
        updateActiveFromScroll();
      }
    };

    const unlockFromUserScroll = (): void => {
      if (lockedId === null) {
        return;
      }
      lockedId = null;
      updateActiveFromScroll();
    };

    const scheduleScrollUpdate = (): void => {
      if (scrollQueued) {
        return;
      }
      scrollQueued = true;
      window.requestAnimationFrame(() => {
        scrollQueued = false;
        updateActiveFromScroll();
      });
    };

    const scrollToTargetId = (id: string, behavior: ScrollBehavior): void => {
      const target = document.getElementById(id);
      if (target !== null) {
        target.scrollIntoView({ behavior, block: "start" });
      }
    };

    const scrollToTop = (behavior: ScrollBehavior): void => {
      window.scrollTo({ top: 0, behavior });
    };

    const clearUrlHash = (): void => {
      if (window.location.hash === "") {
        return;
      }
      try {
        const cleanUrl = `${window.location.pathname}${window.location.search}`;
        window.history.replaceState(window.history.state, "", cleanUrl);
      } catch {
        // Ignore history restrictions on opaque origins.
      }
    };

    // Release hash lock on manual user scroll gestures so scrollspy resumes naturally.
    window.addEventListener("wheel", unlockFromUserScroll, { passive: true });
    window.addEventListener("touchmove", unlockFromUserScroll, { passive: true });
    window.addEventListener("mousedown", (event) => {
      const target = event.target instanceof Element ? event.target : null;
      if (target === null || target.closest(".page-toc") === null) {
        unlockFromUserScroll();
      }
    });
    window.addEventListener("keydown", (event) => {
      if (
        event.key === "ArrowUp" ||
        event.key === "ArrowDown" ||
        event.key === "PageUp" ||
        event.key === "PageDown" ||
        event.key === "Home" ||
        event.key === "End" ||
        event.key === " "
      ) {
        unlockFromUserScroll();
      }
    });
    window.addEventListener("scroll", scheduleScrollUpdate, { passive: true });
    window.addEventListener("resize", () => {
      syncWidePageTocDrawer();
      syncMobileSidebarDrawer();
      scheduleScrollUpdate();
    });
    document.addEventListener(
      "toggle",
      (event) => {
        const target = event.target instanceof Element ? event.target : null;
        if (
          wideViewportQuery.matches &&
          target !== null &&
          target.classList.contains("page-toc-drawer") &&
          !(target as HTMLDetailsElement).open
        ) {
          (target as HTMLDetailsElement).open = true;
        }
      },
      true,
    );
    window.addEventListener("hashchange", () => {
      lockToHash(window.location.hash);
    });

    // Lock clicked in-page TOC links immediately (and handle same-page smooth scrolling).
    document.addEventListener("click", (event) => {
      const target = event.target instanceof Element ? event.target : null;
      const tocLink = target?.closest<HTMLAnchorElement>(".page-toc-list a[href^='#']") ?? null;
      if (tocLink === null || !shouldInterceptLink(tocLink, event)) {
        return;
      }
      const hash = tocLink.getAttribute("href") ?? "";
      const id = decodeHashId(hash);
      if (id === null) {
        return;
      }
      event.preventDefault();
      lockedId = id;
      setActiveToc(id, true);
      scrollToTargetId(id, prefersReducedMotion() ? "instant" : "smooth");
      if (window.location.hash !== hash) {
        try {
          window.history.pushState(null, "", hash);
        } catch {
          window.location.hash = hash;
        }
      }
    });

    if (!isHttpProtocol()) {
      const savedScroll = safeSessionGet(SCROLL_KEY);
      if (savedScroll !== null) {
        const parsed = Number(savedScroll);
        if (Number.isFinite(parsed) && parsed >= 0) {
          sidebar.scrollTop = parsed;
        }
      }
      window.addEventListener("pagehide", () => {
        safeSessionSet(SCROLL_KEY, String(sidebar.scrollTop));
      });
    }

    window.addEventListener("pageshow", (event) => {
      const main = document.getElementById("main");
      if (main !== null) {
        main.classList.remove("is-leaving", "is-entering");
      }
      const pageToc = document.querySelector<HTMLElement>(".page-toc");
      if (pageToc !== null) {
        pageToc.classList.remove("is-leaving", "is-entering");
      }
      if (!isHttpProtocol() && event.persisted) {
        const savedScroll = safeSessionGet(SCROLL_KEY);
        if (savedScroll !== null) {
          const parsed = Number(savedScroll);
          if (Number.isFinite(parsed) && parsed >= 0) {
            sidebar.scrollTop = parsed;
          }
        }
      }
      syncWidePageTocDrawer();
      syncMobileSidebarDrawer();
      collectTocItems();
      if (window.location.hash !== "") {
        lockToHash(window.location.hash);
      } else {
        updateActiveFromScroll();
      }
    });

    syncWidePageTocDrawer();
    syncMobileSidebarDrawer();
    collectTocItems();
    if (window.location.hash !== "") {
      lockToHash(window.location.hash);
    } else {
      updateActiveFromScroll();
    }

    const prefetchPage = (url: URL): Promise<string | null> => {
      const key = normalizePageKey(url);
      const cached = prefetchCache.get(key);
      if (cached !== undefined) {
        return cached;
      }
      const request = fetch(key, { credentials: "same-origin" })
        .then((response) => (response.ok ? response.text() : null))
        .catch(() => null);
      prefetchCache.set(key, request);
      return request;
    };

    const swapPage = async (targetUrl: URL, pushHistory: boolean): Promise<void> => {
      const pageMap = buildSidebarPageMap(sidebar, currentPageHref);
      const targetKey = normalizePageKey(targetUrl);
      const targetSidebarLink = pageMap.get(targetKey);
      if (targetSidebarLink === undefined) {
        window.location.assign(targetUrl.href);
        return;
      }

      const token = ++navToken;
      const oldMain = document.getElementById("main");
      const oldActiveLink = sidebar.querySelector<HTMLAnchorElement>("a[aria-current='page']");
      const oldToc = document.querySelector<HTMLElement>(".page-toc");
      const fetchPromise = prefetchPage(targetUrl);

      if (!prefersReducedMotion()) {
        oldMain?.classList.add("is-leaving");
        oldToc?.classList.add("is-leaving");
      }
      const fadeOutPromise =
        (oldMain !== null || oldToc !== null) && !prefersReducedMotion()
          ? new Promise<void>((resolve) => {
              window.setTimeout(resolve, FADE_MS);
            })
          : Promise.resolve();

      const [html] = await Promise.all([fetchPromise, fadeOutPromise]);
      if (token !== navToken) {
        return;
      }
      if (html === null) {
        window.location.assign(targetUrl.href);
        return;
      }

      const parsed = new DOMParser().parseFromString(html, "text/html");
      const fetchedMain = parsed.getElementById("main");
      if (fetchedMain === null || oldMain === null) {
        window.location.assign(targetUrl.href);
        return;
      }

      currentPageHref = targetUrl.href;
      const importedMain = document.importNode(fetchedMain, true);
      if (!prefersReducedMotion()) {
        importedMain.classList.add("is-entering");
      }
      oldMain.replaceWith(importedMain);

      if (parsed.title !== "") {
        document.title = parsed.title;
      }

      // Refresh depth-relative sidebar, topbar brand, and language-switcher hrefs across soft nav.
      const currentBrandLinks = document.querySelectorAll<HTMLAnchorElement>(".topbar a.brand[href]");
      const fetchedBrandLinks = parsed.querySelectorAll<HTMLAnchorElement>(".topbar a.brand[href]");
      if (currentBrandLinks.length === fetchedBrandLinks.length) {
        for (let i = 0; i < currentBrandLinks.length; i += 1) {
          const nextHref = fetchedBrandLinks[i]?.getAttribute("href");
          if (nextHref !== null && nextHref !== undefined) {
            currentBrandLinks[i]?.setAttribute("href", nextHref);
          }
        }
      }
      const currentLangLinks = document.querySelectorAll<HTMLAnchorElement>(
        ".topbar .lang-switcher a[href]",
      );
      const fetchedLangLinks = parsed.querySelectorAll<HTMLAnchorElement>(
        ".topbar .lang-switcher a[href]",
      );
      if (currentLangLinks.length === fetchedLangLinks.length) {
        for (let i = 0; i < currentLangLinks.length; i += 1) {
          const nextHref = fetchedLangLinks[i]?.getAttribute("href");
          if (nextHref !== null && nextHref !== undefined) {
            currentLangLinks[i]?.setAttribute("href", nextHref);
          }
        }
      }
      const currentLinks = sidebar.querySelectorAll<HTMLAnchorElement>(".nav-group > ul > li > a[href]");
      const parsedSidebar = parsed.querySelector<HTMLElement>(".sidebar");
      const fetchedLinks =
        parsedSidebar?.querySelectorAll<HTMLAnchorElement>(".nav-group > ul > li > a[href]") ?? [];
      if (currentLinks.length === fetchedLinks.length) {
        for (let i = 0; i < currentLinks.length; i += 1) {
          const nextHref = fetchedLinks[i]?.getAttribute("href");
          if (nextHref !== null && nextHref !== undefined) {
            currentLinks[i]?.setAttribute("href", nextHref);
          }
        }
      }

      oldActiveLink?.removeAttribute("aria-current");
      targetSidebarLink.setAttribute("aria-current", "page");
      syncMobileSidebarDrawer(true);
      scrollContainerItemIntoView(sidebar, targetSidebarLink);

      const fetchedToc = parsed.querySelector<HTMLElement>(".page-toc");
      let importedToc: HTMLElement | null = null;
      if (fetchedToc !== null) {
        importedToc = document.importNode(fetchedToc, true);
        if (!prefersReducedMotion()) {
          importedToc.classList.add("is-entering");
        }
        if (oldToc !== null) {
          oldToc.replaceWith(importedToc);
        } else {
          importedMain.insertAdjacentElement("afterend", importedToc);
        }
      } else {
        oldToc?.remove();
      }
      syncWidePageTocDrawer();

      if (pushHistory) {
        try {
          window.history.pushState(null, "", targetUrl.href);
        } catch {
          // Ignore pushState failure.
        }
      }

      collectTocItems();
      const hashId = decodeHashId(targetUrl.hash);
      if (hashId !== null) {
        lockedId = tocItems.some((item) => item.id === hashId) ? hashId : null;
        scrollToTargetId(hashId, "instant");
        updateActiveFromScroll();
      } else {
        lockedId = null;
        scrollToTop("instant");
        updateActiveFromScroll();
      }

      if (!prefersReducedMotion()) {
        window.requestAnimationFrame(() => {
          importedMain.classList.remove("is-entering");
          importedToc?.classList.remove("is-entering");
        });
      }
    };

    const resolveKnownHandbookUrl = (rawHref: string | null): URL | null => {
      if (rawHref === null || rawHref === "") {
        return null;
      }
      try {
        const url = new URL(rawHref, currentPageHref);
        const pageMap = buildSidebarPageMap(sidebar, currentPageHref);
        return pageMap.has(normalizePageKey(url)) ? url : null;
      } catch {
        return null;
      }
    };

    if (isHttpProtocol()) {
      document.addEventListener("click", (event) => {
        const target = event.target instanceof Element ? event.target : null;
        const langLink = target?.closest<HTMLAnchorElement>(".lang-switcher a[data-lang-choice]") ?? null;
        if (langLink === null) {
          return;
        }
        const choice = langLink.dataset["langChoice"];
        if (choice === "en" || choice === "de" || choice === "de-ch") {
          safeLocalSet("kestic-lang", choice);
        }
      });

      const handlePrefetch = (event: Event): void => {
        const target = event.target instanceof Element ? event.target : null;
        const link = target?.closest<HTMLAnchorElement>("a[href]") ?? null;
        if (link === null) {
          return;
        }
        if (link.closest(".page-toc") !== null) {
          return;
        }
        const url = resolveKnownHandbookUrl(link.getAttribute("href"));
        if (url !== null && normalizePageKey(url) !== normalizePageKey(new URL(window.location.href))) {
          void prefetchPage(url);
        }
      };

      sidebar.addEventListener("pointerenter", handlePrefetch, true);
      sidebar.addEventListener("focusin", handlePrefetch);
      document.addEventListener("pointerenter", (event) => {
        const target = event.target instanceof Element ? event.target : null;
        if (target?.closest("#main") !== null) {
          handlePrefetch(event);
        }
      }, true);
      document.addEventListener("focusin", (event) => {
        const target = event.target instanceof Element ? event.target : null;
        if (target?.closest("#main") !== null) {
          handlePrefetch(event);
        }
      });

      document.addEventListener("click", (event) => {
        const target = event.target instanceof Element ? event.target : null;
        const link = target?.closest<HTMLAnchorElement>("a[href]") ?? null;
        if (link === null || !shouldInterceptLink(link, event)) {
          return;
        }
        if (link.closest(".page-toc") !== null) {
          return;
        }
        const inSidebar = sidebar.contains(link);
        const inMain = target?.closest("#main") !== null;
        if (!inSidebar && !inMain) {
          return;
        }
        const targetUrl = resolveKnownHandbookUrl(link.getAttribute("href"));
        if (targetUrl === null) {
          return;
        }

        event.preventDefault();
        if (inSidebar) {
          syncMobileSidebarDrawer(true);
        }
        const currentUrl = new URL(currentPageHref);
        if (normalizePageKey(targetUrl) === normalizePageKey(currentUrl)) {
          const hash = targetUrl.hash;
          const id = decodeHashId(hash);
          if (id !== null) {
            lockedId = tocItems.some((item) => item.id === id) ? id : null;
            scrollToTargetId(id, prefersReducedMotion() ? "instant" : "smooth");
            updateActiveFromScroll();
            if (window.location.hash !== hash) {
              try {
                window.history.pushState(null, "", hash);
                currentPageHref = window.location.href;
              } catch {
                window.location.hash = hash;
                currentPageHref = window.location.href;
              }
            }
          } else {
            lockedId = null;
            clearUrlHash();
            currentPageHref = window.location.href;
            scrollToTop(prefersReducedMotion() ? "instant" : "smooth");
            updateActiveFromScroll();
          }
          return;
        }

        void swapPage(targetUrl, true);
      });

      window.addEventListener("popstate", () => {
        const targetUrl = new URL(window.location.href);
        const pageMap = buildSidebarPageMap(sidebar, currentPageHref);
        if (!pageMap.has(normalizePageKey(targetUrl))) {
          return;
        }
        const currentActive = sidebar.querySelector<HTMLAnchorElement>("a[aria-current='page']");
        const currentKey =
          currentActive !== null
            ? normalizePageKey(new URL(currentActive.getAttribute("href") ?? "", currentPageHref))
            : "";
        if (normalizePageKey(targetUrl) === currentKey) {
          currentPageHref = targetUrl.href;
          const id = decodeHashId(targetUrl.hash);
          if (id !== null) {
            lockedId = tocItems.some((item) => item.id === id) ? id : null;
            scrollToTargetId(id, "instant");
            updateActiveFromScroll();
          } else {
            lockedId = null;
            scrollToTop("instant");
            updateActiveFromScroll();
          }
          return;
        }
        void swapPage(targetUrl, false);
      });
    } else {
      // Offline file:// fallback: preserve sidebar scrollTop & animate TOC across page loads.
      sidebar.addEventListener("click", (event) => {
        const target = event.target instanceof Element ? event.target : null;
        const link = target?.closest<HTMLAnchorElement>(".nav-group > ul > li > a[href]") ?? null;
        if (link === null || !shouldInterceptLink(link, event)) {
          return;
        }
        syncMobileSidebarDrawer(true);
        const targetUrl = new URL(link.getAttribute("href") ?? "", window.location.href);
        const currentUrl = new URL(window.location.href);
        if (targetUrl.pathname === currentUrl.pathname) {
          event.preventDefault();
          lockedId = null;
          clearUrlHash();
          scrollToTop(prefersReducedMotion() ? "instant" : "smooth");
          updateActiveFromScroll();
          return;
        }

        safeSessionSet(SCROLL_KEY, String(sidebar.scrollTop));
        if (prefersReducedMotion()) {
          return;
        }

        event.preventDefault();
        const token = ++navToken;
        const main = document.getElementById("main");
        const pageToc = document.querySelector<HTMLElement>(".page-toc");
        main?.classList.add("is-leaving");
        pageToc?.classList.add("is-leaving");
        void new Promise<void>((resolve) => window.setTimeout(resolve, FADE_MS)).then(() => {
          if (token === navToken) {
            window.location.assign(targetUrl.href);
          }
        });
      });
    }
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initDocsNav, { once: true });
  } else {
    initDocsNav();
  }
})();

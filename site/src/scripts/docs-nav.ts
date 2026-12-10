// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Handbook client enhancements compiled at build time into a classic inline <script>
// (no ESM imports/exports, works identically over https:// and file://):
// 1. Theme toggle (auto -> light -> dark, persisted in localStorage)
// 2. Scrollspy + hash-locked active chapter highlight (aria-current="location")
// 3. Smooth .sidebar-toc open/close transitions and scrollTop preservation
// 4. Zero-flicker DOMParser + importNode soft navigation on http:/https: with file:// fallback

(() => {
  const docEl = document.documentElement;
  if (docEl.dataset["docsNavInit"] === "1") {
    return;
  }
  docEl.dataset["docsNavInit"] = "1";

  const THEME_KEY = "kestic-theme";
  const SCROLL_KEY = "kestic-docs-sidebar-scroll";
  const ANIMATE_TOC_KEY = "kestic-docs-animate-toc";
  const FADE_MS = 95;
  const TOC_TRANSITION_MS = 220;
  const reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");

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
    const nextAction: Record<Theme, string> = {
      auto: "Switch to light theme",
      light: "Switch to dark theme",
      dark: "Switch to system theme",
    };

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
      let current = readTheme();
      const render = (): void => {
        if (label !== null) {
          label.textContent = current;
        }
        const action = nextAction[current];
        button.setAttribute("aria-label", `Theme: ${current}. ${action}`);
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

  const scrollSidebarItemIntoView = (sidebar: HTMLElement | null, link: HTMLElement): void => {
    if (sidebar === null || sidebar.scrollHeight <= sidebar.clientHeight + 2) {
      return;
    }
    const sidebarRect = sidebar.getBoundingClientRect();
    const linkRect = link.getBoundingClientRect();
    const pad = 12;
    if (linkRect.top < sidebarRect.top + pad) {
      sidebar.scrollTop -= sidebarRect.top + pad - linkRect.top;
    } else if (linkRect.bottom > sidebarRect.bottom - pad) {
      sidebar.scrollTop += linkRect.bottom - (sidebarRect.bottom - pad);
    }
  };

  const clearTocAnimationStyles = (toc: HTMLElement): void => {
    toc.classList.remove("is-animating");
    toc.style.maxHeight = "";
    toc.style.opacity = "";
  };

  const waitForTransitionOrTimeout = (el: HTMLElement, ms: number): Promise<void> =>
    new Promise((resolve) => {
      let settled = false;
      const done = (): void => {
        if (settled) {
          return;
        }
        settled = true;
        el.removeEventListener("transitionend", onEnd);
        window.clearTimeout(timer);
        resolve();
      };
      const onEnd = (event: TransitionEvent): void => {
        if (event.target === el) {
          done();
        }
      };
      el.addEventListener("transitionend", onEnd);
      const timer = window.setTimeout(done, ms);
    });

  const collapseToc = async (toc: HTMLElement | null): Promise<void> => {
    if (toc === null) {
      return;
    }
    if (prefersReducedMotion()) {
      toc.remove();
      return;
    }
    const height = toc.getBoundingClientRect().height || toc.scrollHeight;
    toc.classList.add("is-animating");
    toc.style.maxHeight = `${height}px`;
    toc.style.opacity = "1";
    // Force layout so the transition from full height to 0 starts cleanly.
    void toc.offsetHeight;
    toc.style.maxHeight = "0px";
    toc.style.opacity = "0";
    await waitForTransitionOrTimeout(toc, TOC_TRANSITION_MS);
    toc.remove();
  };

  const expandToc = (toc: HTMLElement | null): void => {
    if (toc === null || prefersReducedMotion()) {
      return;
    }
    const targetHeight = toc.scrollHeight;
    if (targetHeight <= 0) {
      return;
    }
    toc.classList.add("is-animating");
    toc.style.maxHeight = "0px";
    toc.style.opacity = "0";
    void toc.offsetHeight;
    toc.style.maxHeight = `${targetHeight}px`;
    toc.style.opacity = "1";
    void waitForTransitionOrTimeout(toc, TOC_TRANSITION_MS).then(() => {
      clearTocAnimationStyles(toc);
    });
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

    interface DetachedToc {
      readonly anchor: HTMLElement;
      readonly el: HTMLElement;
    }

    let tocItems: TocItem[] = [];
    let activeTocId = "";
    let lockedId: string | null = null;
    let scrollQueued = false;
    let navToken = 0;
    let currentPageHref = window.location.href;
    let detachedToc: DetachedToc | null = null;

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
            scrollSidebarItemIntoView(sidebar, item.link);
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
      const links = sidebar.querySelectorAll<HTMLAnchorElement>(".sidebar-toc a[href^='#']");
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
        setActiveToc(lockedId, false);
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
      if (target === null || target.closest(".sidebar-toc") === null) {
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
    window.addEventListener("resize", scheduleScrollUpdate);
    window.addEventListener("hashchange", () => {
      lockToHash(window.location.hash);
    });

    // Lock clicked in-page TOC links immediately (and handle same-page smooth scrolling).
    sidebar.addEventListener("click", (event) => {
      const target = event.target instanceof Element ? event.target : null;
      const tocLink = target?.closest<HTMLAnchorElement>(".sidebar-toc a[href^='#']") ?? null;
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
      if (safeSessionGet(ANIMATE_TOC_KEY) === "1") {
        safeSessionSet(ANIMATE_TOC_KEY, null);
        expandToc(sidebar.querySelector<HTMLElement>("ul.sidebar-toc"));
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
      if (detachedToc !== null && detachedToc.anchor.isConnected && sidebar.querySelector("ul.sidebar-toc") === null) {
        clearTocAnimationStyles(detachedToc.el);
        detachedToc.anchor.insertAdjacentElement("afterend", detachedToc.el);
      }
      detachedToc = null;
      if (!isHttpProtocol() && event.persisted) {
        const savedScroll = safeSessionGet(SCROLL_KEY);
        if (savedScroll !== null) {
          const parsed = Number(savedScroll);
          if (Number.isFinite(parsed) && parsed >= 0) {
            sidebar.scrollTop = parsed;
          }
        }
      }
      collectTocItems();
      if (window.location.hash !== "") {
        lockToHash(window.location.hash);
      } else {
        updateActiveFromScroll();
      }
    });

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
      const oldToc = sidebar.querySelector<HTMLElement>("ul.sidebar-toc");
      if (detachedToc === null && oldActiveLink !== null && oldToc !== null) {
        detachedToc = { anchor: oldActiveLink, el: oldToc };
      }
      const fetchPromise = prefetchPage(targetUrl);

      if (oldMain !== null && !prefersReducedMotion()) {
        oldMain.classList.add("is-leaving");
      }
      const fadeOutPromise =
        oldMain !== null && !prefersReducedMotion()
          ? new Promise<void>((resolve) => {
              window.setTimeout(resolve, FADE_MS);
            })
          : Promise.resolve();
      const collapsePromise = collapseToc(oldToc);

      const [html] = await Promise.all([fetchPromise, fadeOutPromise, collapsePromise]);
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

      detachedToc = null;
      currentPageHref = targetUrl.href;
      const importedMain = document.importNode(fetchedMain, true);
      if (!prefersReducedMotion()) {
        importedMain.classList.add("is-entering");
      }
      oldMain.replaceWith(importedMain);

      if (parsed.title !== "") {
        document.title = parsed.title;
      }

      // Refresh depth-relative sidebar and topbar brand hrefs so dist-offline/ also works over HTTP.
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
      scrollSidebarItemIntoView(sidebar, targetSidebarLink);

      const fetchedToc = parsedSidebar?.querySelector<HTMLElement>("ul.sidebar-toc") ?? null;
      if (fetchedToc !== null) {
        const importedToc = document.importNode(fetchedToc, true);
        targetSidebarLink.insertAdjacentElement("afterend", importedToc);
        expandToc(importedToc);
      }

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
      const handlePrefetch = (event: Event): void => {
        const target = event.target instanceof Element ? event.target : null;
        const link = target?.closest<HTMLAnchorElement>("a[href]") ?? null;
        if (link === null) {
          return;
        }
        if (sidebar.contains(link) && link.closest(".sidebar-toc") !== null) {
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
        if (sidebar.contains(link) && link.closest(".sidebar-toc") !== null) {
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
        safeSessionSet(ANIMATE_TOC_KEY, "1");
        if (prefersReducedMotion()) {
          return;
        }

        event.preventDefault();
        const token = ++navToken;
        const main = document.getElementById("main");
        if (main !== null) {
          main.classList.add("is-leaving");
        }
        const oldActive = sidebar.querySelector<HTMLAnchorElement>("a[aria-current='page']");
        const oldToc = sidebar.querySelector<HTMLElement>("ul.sidebar-toc");
        if (detachedToc === null && oldActive !== null && oldToc !== null) {
          detachedToc = { anchor: oldActive, el: oldToc };
        }
        void Promise.all([
          collapseToc(oldToc),
          new Promise<void>((resolve) => window.setTimeout(resolve, FADE_MS)),
        ]).then(() => {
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

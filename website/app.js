(() => {
  "use strict";

  const THEMES = {
    syncify: { name: "Syncify", description: "Violet accent on slate: the default palette." },
    tinta: { name: "Ink", description: "Monochrome graphite: only cover art adds color." },
    camaleon: { name: "Chameleon", description: "Interface tint adapts to the playing album cover." },
    consola: { name: "Console", description: "Amber accent on neutral charcoal." },
    riso: { name: "Riso", description: "Warm paper with two inks: cobalt blue and pink." },
    spotify: { name: "Spotify", description: "Green accent on deep charcoal." },
    apple_music: { name: "Apple Music", description: "Crimson red on midnight gray." },
    tidal: { name: "Tidal", description: "High-resolution cyan on pure dark ground." },
    qobuz: { name: "Qobuz", description: "Audiophile blue on deep sapphire." },
    deezer: { name: "Deezer", description: "Purple accent on dark plum." },
    soundcloud: { name: "SoundCloud", description: "Warm orange on matte carbon." }
  };

  const STORAGE_KEY = "syncify.site.theme";
  const DEFAULT_THEME = "syncify";

  const root = document.documentElement;
  const select = document.getElementById("theme-select");
  const themeButtons = Array.from(document.querySelectorAll(".theme-btn"));
  const themeNameEl = document.getElementById("active-theme-name");
  const themeDescEl = document.getElementById("active-theme-desc");
  const metaThemeColor = document.querySelector('meta[name="theme-color"]');

  function isValidTheme(id) {
    return Object.prototype.hasOwnProperty.call(THEMES, id);
  }

  function storedTheme() {
    try {
      const value = localStorage.getItem(STORAGE_KEY);
      return value && isValidTheme(value) ? value : null;
    } catch (_err) {
      return null;
    }
  }

  function applyTheme(id, persist) {
    const theme = isValidTheme(id) ? id : DEFAULT_THEME;
    root.dataset.theme = theme;

    if (select) select.value = theme;

    for (const btn of themeButtons) {
      const active = btn.dataset.theme === theme;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-pressed", String(active));
    }

    if (themeNameEl) themeNameEl.textContent = THEMES[theme].name;
    if (themeDescEl) themeDescEl.textContent = THEMES[theme].description;

    if (metaThemeColor) {
      const bg = getComputedStyle(root).getPropertyValue("--bg").trim();
      if (bg) metaThemeColor.setAttribute("content", bg);
    }

    if (persist) {
      try {
        localStorage.setItem(STORAGE_KEY, theme);
      } catch (_err) {
        /* Private mode: theme still applies for this visit. */
      }
    }
  }

  applyTheme(storedTheme() || DEFAULT_THEME, false);

  if (select) {
    select.addEventListener("change", (event) => applyTheme(event.target.value, true));
  }
  for (const btn of themeButtons) {
    btn.addEventListener("click", () => applyTheme(btn.dataset.theme, true));
  }

  /* ---------- Dual Hero Scroll Animation (ONLY animation on the site) ----------
     1. Isotype facets start separated and join smoothly into the unified mark.
     2. Axis Pivot SYNCIFY letters start scattered and align onto #axis-line. */
  const heroAnimOn = root.classList.contains("hero-anim-on");
  const heroStage = document.querySelector(".hero-stage");
  const markA = document.querySelector(".hero-mark .mk-a");
  const markB = document.querySelector(".hero-mark .mk-b");
  const markSeam = document.querySelector(".hero-mark .mk-seam");
  const glyphs = Array.from(document.querySelectorAll(".glyph"));
  const axisLine = document.getElementById("axis-line");

  const SCATTER = [
    { dx: -4, dy: -14, deg: -18 },
    { dx: -4, dy: 20, deg: 20 },
    { dx: 6, dy: -26, deg: -22 },
    { dx: 0, dy: 30, deg: 24 },
    { dx: -6, dy: -32, deg: -24 },
    { dx: 6, dy: 34, deg: 26 },
    { dx: 8, dy: -28, deg: -22 }
  ];

  const clamp = (v) => Math.min(1, Math.max(0, v));
  let lastProgress = -1;

  function renderHeroProgress(raw) {
    const p = clamp(raw);
    if (Math.abs(p - lastProgress) < 0.001) return;
    lastProgress = p;

    const t = 1 - Math.pow(p, 1.35);

    if (markA) markA.style.transform = `translate(${(-10 * t).toFixed(2)}px, ${(-4 * t).toFixed(2)}px)`;
    if (markB) markB.style.transform = `translate(${(10 * t).toFixed(2)}px, ${(4 * t).toFixed(2)}px)`;
    if (markSeam) {
      markSeam.style.transform = `scale(${(0.55 + 0.45 * p).toFixed(3)})`;
      markSeam.style.opacity = (0.2 + 0.8 * p).toFixed(3);
    }

    if (axisLine) axisLine.style.opacity = (0.3 + 0.7 * p).toFixed(2);
    glyphs.forEach((glyph, i) => {
      const s = SCATTER[i];
      if (!s) return;
      glyph.style.transform = `translate(${(s.dx * t).toFixed(2)}px, ${(s.dy * t).toFixed(2)}px) rotate(${(s.deg * t).toFixed(2)}deg)`;
    });
  }

  function updateHeroFromScroll() {
    if (!heroStage) return;
    const rect = heroStage.getBoundingClientRect();
    const headerH = parseFloat(getComputedStyle(root).getPropertyValue("--header-h")) || 64;
    const travel = Math.max(1, rect.height - (window.innerHeight - headerH));
    const scrolled = clamp(-rect.top / travel);
    renderHeroProgress(scrolled / 0.72);
  }

  if (heroAnimOn && heroStage) {
    let rafQueued = false;
    const onScroll = () => {
      if (rafQueued) return;
      rafQueued = true;
      requestAnimationFrame(() => {
        rafQueued = false;
        updateHeroFromScroll();
      });
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", onScroll, { passive: true });
    updateHeroFromScroll();
  }

  /* ---------- Mobile Navigation Drawer ---------- */
  const navToggle = document.getElementById("nav-toggle");
  const mobileNav = document.getElementById("mobile-nav");

  function setMobileNav(open, returnFocus = false) {
    if (!navToggle || !mobileNav) return;
    navToggle.setAttribute("aria-expanded", String(open));
    navToggle.setAttribute("aria-label", open ? "Close menu" : "Open menu");
    mobileNav.hidden = !open;
    if (!open && returnFocus) navToggle.focus();
  }

  if (navToggle && mobileNav) {
    navToggle.addEventListener("click", () => {
      setMobileNav(mobileNav.hidden, false);
    });
    mobileNav.addEventListener("click", (event) => {
      if (event.target.closest("a")) setMobileNav(false, false);
    });
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && !mobileNav.hidden) {
        setMobileNav(false, true);
      }
    });
    document.addEventListener("click", (event) => {
      if (mobileNav.hidden) return;
      if (!mobileNav.contains(event.target) && !navToggle.contains(event.target)) {
        setMobileNav(false, false);
      }
    });
    const desktopMq = window.matchMedia("(min-width: 1025px)");
    const onDesktopChange = (event) => {
      if (event.matches && !mobileNav.hidden) setMobileNav(false, false);
    };
    if (desktopMq.addEventListener) desktopMq.addEventListener("change", onDesktopChange);
    else if (desktopMq.addListener) desktopMq.addListener(onDesktopChange);
  }

  /* ---------- OS Recommendation Highlight in Install ---------- */
  function detectDesktopOS() {
    const ua = (navigator.userAgent || "").toLowerCase();
    if ((navigator.userAgentData && navigator.userAgentData.mobile) || /android|iphone|ipad|ipod/.test(ua)) {
      return null;
    }
    const platform = (
      (navigator.userAgentData && navigator.userAgentData.platform) ||
      navigator.platform ||
      ua
    ).toLowerCase();
    if (/mac|android|iphone|ipad|ipod/.test(platform)) return null;
    if (platform.includes("win")) return "windows";
    if (platform.includes("linux")) return "linux";
    return null;
  }

  const detectedOS = detectDesktopOS();
  if (detectedOS) {
    const row = document.querySelector(`.install-row[data-os="${detectedOS}"]`);
    if (row) {
      row.classList.add("is-recommended");
      const tag = row.querySelector(".os-tag");
      if (tag) tag.hidden = false;
    }
  }

  /* ---------- Footer Year ---------- */
  const yearEl = document.getElementById("year");
  if (yearEl) yearEl.textContent = String(new Date().getFullYear());
})();

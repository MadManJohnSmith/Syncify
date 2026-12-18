(() => {
  "use strict";

  /* ---------- Themes ----------
     Same ids, names and descriptions as the app (ui/src/composables/useTheme.ts).
     The page, the logo and every app screen drawn on it read the same CSS
     variables, so one switch restyles all of them. */
  const THEMES = {
    syncify: { name: "Syncify", description: "Violet accent on slate: the default palette." },
    tinta: { name: "Ink", description: "Monochrome: the only color comes from the cover art." },
    camaleon: { name: "Chameleon", description: "The interface takes on the color of the playing album." },
    consola: { name: "Console", description: "Amber on neutral charcoal." },
    riso: { name: "Riso", description: "Cool paper with two inks: blue and pink." },
    spotify: { name: "Spotify", description: "Vibrant green on jet black." },
    apple_music: { name: "Apple Music", description: "Crimson red on polished midnight gray." },
    tidal: { name: "Tidal", description: "High-resolution cyan on pure black." },
    qobuz: { name: "Qobuz", description: "Deep audiophile blue on dark sapphire." },
    deezer: { name: "Deezer", description: "Dynamic neon purple on charcoal." },
    soundcloud: { name: "SoundCloud", description: "Warm orange on matte carbon." }
  };

  const STORAGE_KEY = "syncify.site.theme";
  const DEFAULT_THEME = "syncify";

  const root = document.documentElement;
  const select = document.getElementById("theme-select");
  const themeName = document.getElementById("theme-name");
  const themeDescription = document.getElementById("theme-description");
  const chips = Array.from(document.querySelectorAll(".theme-chip"));
  const metaThemeColor = document.querySelector('meta[name="theme-color"]');
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  function isValidTheme(id) {
    return Object.prototype.hasOwnProperty.call(THEMES, id);
  }

  function storedTheme() {
    try {
      const value = localStorage.getItem(STORAGE_KEY);
      return value && isValidTheme(value) ? value : null;
    } catch (_error) {
      return null;
    }
  }

  function applyTheme(id, persist) {
    const theme = isValidTheme(id) ? id : DEFAULT_THEME;
    root.dataset.theme = theme;

    if (select) select.value = theme;

    for (const chip of chips) {
      const active = chip.dataset.theme === theme;
      chip.classList.toggle("is-active", active);
      chip.setAttribute("aria-pressed", String(active));
    }

    if (themeName) themeName.textContent = THEMES[theme].name;
    if (themeDescription) themeDescription.textContent = THEMES[theme].description;

    if (metaThemeColor) {
      const background = getComputedStyle(root).getPropertyValue("--bg").trim();
      if (background) metaThemeColor.setAttribute("content", background);
    }

    if (persist) {
      try {
        localStorage.setItem(STORAGE_KEY, theme);
      } catch (_error) {
        /* Private mode: the theme still applies for this visit. */
      }
    }
  }

  applyTheme(storedTheme() || DEFAULT_THEME, false);

  if (select) {
    select.addEventListener("change", (event) => applyTheme(event.target.value, true));
  }
  for (const chip of chips) {
    chip.addEventListener("click", () => applyTheme(chip.dataset.theme, true));
  }

  /* ---------- Split Pulse on the header mark ----------
     Facets shear 2.5 px and the seam scales to 1.08, then return to rest. */
  const brand = document.querySelector(".brand");
  let pulseTimer = 0;
  function pulse() {
    if (!brand || reduceMotion) return;
    clearTimeout(pulseTimer);
    brand.classList.add("is-pulsing");
    pulseTimer = setTimeout(() => brand.classList.remove("is-pulsing"), 280);
  }
  if (brand) {
    brand.addEventListener("mouseenter", pulse);
    brand.addEventListener("click", pulse);
    brand.addEventListener("focus", pulse);
  }

  /* ---------- Axis Pivot ----------
     Phase 0: letters scattered around their pivots. Phase 1: one axis.
     The phase follows the stage's place on screen: the letters align as the
     stage scrolls up to the middle of the window and scatter again when it
     goes back down. The slider and the buttons set it by hand until the next
     scroll. */
  const SCATTER = [
    { dx: -4, dy: -16, deg: -22 },
    { dx: -6, dy: 34, deg: 26 },
    { dx: 8, dy: -54, deg: -30 },
    { dx: 0, dy: 76, deg: 34 },
    { dx: -10, dy: -98, deg: -38 },
    { dx: 10, dy: 120, deg: 42 },
    { dx: 14, dy: -142, deg: -46 }
  ];
  const stage = document.getElementById("axis-stage");
  const glyphs = Array.from(document.querySelectorAll(".glyph"));
  const slider = document.getElementById("phase-slider");
  const readout = document.getElementById("phase-readout");
  const axisLine = document.getElementById("axis-line");
  const phaseChips = Array.from(document.querySelectorAll(".phase-chip"));
  let phase = -1;

  function setPhase(value) {
    const p = Math.min(1, Math.max(0, value));
    if (Math.abs(p - phase) < 0.001) return;
    phase = p;
    if (slider) slider.value = String(Math.round(p * 100));
    if (readout) {
      readout.textContent = p <= 0.02
        ? "State: scattered"
        : p >= 0.98
          ? "State: aligned on one axis"
          : `State: converging · ${Math.round(p * 100)}%`;
    }
    if (axisLine) axisLine.style.opacity = (0.35 + 0.65 * p).toFixed(2);
    const t = 1 - Math.pow(p, 1.35);
    glyphs.forEach((glyph, i) => {
      const s = SCATTER[i];
      glyph.style.transform = `translate(${(s.dx * t).toFixed(2)}px, ${(s.dy * t).toFixed(2)}px) rotate(${(s.deg * t).toFixed(2)}deg)`;
    });
    for (const chip of phaseChips) {
      chip.setAttribute("aria-pressed", String(Math.abs(p - parseFloat(chip.dataset.phase)) < 0.04));
    }
  }

  function phaseFromScroll() {
    if (!stage) return 1;
    const rect = stage.getBoundingClientRect();
    const vh = window.innerHeight || 1;
    const center = rect.top + rect.height / 2;
    // Scattered while the stage's centre is at the bottom edge of the window,
    // aligned once it reaches 55% of the window height.
    return (vh - center) / (vh * 0.45);
  }

  for (const chip of phaseChips) {
    chip.addEventListener("click", () => setPhase(parseFloat(chip.dataset.phase)));
  }
  if (slider) slider.addEventListener("input", () => setPhase(slider.value / 100));

  if (reduceMotion) {
    setPhase(1);
  } else {
    let queued = false;
    const onScroll = () => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => {
        queued = false;
        setPhase(phaseFromScroll());
      });
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", onScroll);
    setPhase(phaseFromScroll());
  }

  /* ---------- Header and footer ---------- */
  const header = document.querySelector(".site-header");
  if (header) {
    const updateHeader = () => header.classList.toggle("is-scrolled", window.scrollY > 8);
    updateHeader();
    window.addEventListener("scroll", updateHeader, { passive: true });
  }

  const year = document.getElementById("year");
  if (year) year.textContent = String(new Date().getFullYear());
})();

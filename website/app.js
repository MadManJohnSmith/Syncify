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
    riso: { name: "Riso", description: "Warm paper with two inks: cobalt blue and pink." },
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
    if (isValidTheme(chip.dataset.theme)) chip.title = THEMES[chip.dataset.theme].description;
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

  /* ---------- Scenes ----------
     Every section is a scene: with html.scenes-on (set in the page head when
     the visitor has no reduced-motion preference) it stays pinned while you
     scroll through it, and each part of the scroll is one state. A scene has
     data-steps states; the current one goes to data-step, the progress
     through the scene to --p and the progress through the current state to
     --sp. Inside a scene:
       data-at="k"     is-on at state k, is-done after it
       data-from="k"   is-in from state k on
       data-until="k"  is-out after state k
       data-on="k"     is-lit from state k on (styling only, never hidden)
     Without pinning, every scene rests in its final state (or data-rest). */
  const pinned = root.classList.contains("scenes-on");
  const header = document.querySelector(".site-header");

  const scenes = Array.from(document.querySelectorAll(".scene")).map((el) => ({
    el,
    steps: Math.max(1, parseInt(el.dataset.steps, 10) || 1),
    at: Array.from(el.querySelectorAll("[data-at]")),
    from: Array.from(el.querySelectorAll("[data-from]")),
    until: Array.from(el.querySelectorAll("[data-until]")),
    on: Array.from(el.querySelectorAll("[data-on]")),
    rail: [],
    step: -1
  }));

  const clamp = (value) => Math.min(1, Math.max(0, value));

  function setStep(scene, step) {
    if (step === scene.step) return;
    scene.step = step;
    scene.el.dataset.step = String(step);
    for (const node of scene.at) {
      const k = Number(node.dataset.at);
      node.classList.toggle("is-on", k === step);
      node.classList.toggle("is-done", k < step);
    }
    for (const node of scene.from) node.classList.toggle("is-in", step >= Number(node.dataset.from));
    for (const node of scene.until) node.classList.toggle("is-out", step > Number(node.dataset.until));
    for (const node of scene.on) node.classList.toggle("is-lit", step >= Number(node.dataset.on));
    scene.rail.forEach((button, i) => {
      button.classList.toggle("is-on", i === step);
      if (i === step) button.setAttribute("aria-current", "step");
      else button.removeAttribute("aria-current");
    });
    scene.el.dispatchEvent(new CustomEvent("scene:step", { detail: step }));
  }

  function scrollToStep(scene, step) {
    const top = window.scrollY + scene.el.getBoundingClientRect().top;
    const travel = scene.el.offsetHeight - window.innerHeight;
    const target = step === 0 ? top : top + travel * ((step + 0.5) / scene.steps);
    window.scrollTo({ top: target, behavior: reduceMotion ? "auto" : "smooth" });
  }

  function stepLabel(scene, i) {
    const copy = scene.el.querySelector(`.step-copy[data-at="${i}"] h3`);
    const name = copy ? copy.textContent.replace(/^\d+/, "").trim() : "";
    return `Step ${i + 1} of ${scene.steps}${name ? `: ${name}` : ""}`;
  }

  /* Axis Pivot: phase 0 has the letters scattered around their pivots,
     phase 1 puts them on one axis. It follows the scroll through its scene
     and is complete a little before the scene ends. */
  const SCATTER = [
    { dx: -4, dy: -14, deg: -18 },
    { dx: -4, dy: 20, deg: 20 },
    { dx: 6, dy: -26, deg: -22 },
    { dx: 0, dy: 30, deg: 24 },
    { dx: -6, dy: -32, deg: -24 },
    { dx: 6, dy: 34, deg: 26 },
    { dx: 8, dy: -28, deg: -22 }
  ];
  const glyphs = Array.from(document.querySelectorAll(".glyph"));
  const axisLine = document.getElementById("axis-line");
  let phase = -1;

  function setPhase(value) {
    const p = clamp(value);
    if (Math.abs(p - phase) < 0.001) return;
    phase = p;
    if (axisLine) axisLine.style.opacity = (0.3 + 0.7 * p).toFixed(2);
    const t = 1 - Math.pow(p, 1.35);
    glyphs.forEach((glyph, i) => {
      const s = SCATTER[i];
      glyph.style.transform = `translate(${(s.dx * t).toFixed(2)}px, ${(s.dy * t).toFixed(2)}px) rotate(${(s.deg * t).toFixed(2)}deg)`;
    });
  }

  /* Themes scene: the preview window shows the theme named by the current
     state and goes back to the site's theme on the last one. */
  const preview = document.getElementById("theme-preview");
  const themeScene = preview ? preview.closest(".scene") : null;
  if (themeScene) {
    themeScene.addEventListener("scene:step", () => {
      const current = themeScene.querySelector(".step-copy.is-on[data-preview-theme]");
      if (current) preview.dataset.preview = current.dataset.previewTheme;
      else delete preview.dataset.preview;
    });
  }

  function update() {
    const vh = window.innerHeight || 1;
    for (const scene of scenes) {
      const rect = scene.el.getBoundingClientRect();
      if (rect.bottom < -vh || rect.top > vh * 2) continue;
      const travel = rect.height - vh;
      const p = travel > 0 ? clamp(-rect.top / travel) : rect.top <= 0 ? 1 : 0;
      const step = Math.min(scene.steps - 1, Math.floor(p * scene.steps));
      const sp = clamp(p * scene.steps - step);
      scene.el.style.setProperty("--p", p.toFixed(4));
      scene.el.style.setProperty("--sp", sp.toFixed(4));
      setStep(scene, step);
      if (scene.el.classList.contains("scene-hero")) setPhase(p / 0.42);
    }
  }

  if (pinned) {
    if (header) root.style.setProperty("--header-h", `${header.offsetHeight}px`);

    for (const scene of scenes) {
      if (scene.steps < 2) continue;
      const rail = document.createElement("ol");
      rail.className = "scene-rail";
      rail.setAttribute("aria-label", "States of this section");
      for (let i = 0; i < scene.steps; i += 1) {
        const item = document.createElement("li");
        const button = document.createElement("button");
        button.type = "button";
        button.setAttribute("aria-label", stepLabel(scene, i));
        button.addEventListener("click", () => scrollToStep(scene, i));
        item.appendChild(button);
        rail.appendChild(item);
        scene.rail.push(button);
      }
      scene.el.querySelector(".scene-pin").appendChild(rail);

      for (const button of scene.el.querySelectorAll("[data-goto]")) {
        button.addEventListener("click", () => scrollToStep(scene, Number(button.dataset.goto)));
      }

      /* Keyboard: focusing a link that belongs to a later state scrolls to
         that state, so focus never lands on something hidden. */
      scene.el.addEventListener("focusin", (event) => {
        const owner = event.target.closest("[data-at], [data-from]");
        if (!owner || owner.closest(".scene-rail") || owner.matches("[data-goto]")) return;
        const k = Number(owner.dataset.at ?? owner.dataset.from);
        const visible = owner.dataset.at !== undefined ? scene.step === k : scene.step >= k;
        if (!visible) scrollToStep(scene, k);
      });
    }

    let queued = false;
    const onScroll = () => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => {
        queued = false;
        update();
      });
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", () => {
      if (header) root.style.setProperty("--header-h", `${header.offsetHeight}px`);
      onScroll();
    });
    update();
  } else {
    for (const scene of scenes) {
      const rest = scene.el.dataset.rest;
      const step = rest !== undefined && rest !== "all" ? Number(rest) : scene.steps - 1;
      scene.el.style.setProperty("--p", "1");
      scene.el.style.setProperty("--sp", "1");
      setStep(scene, step);
    }
    setPhase(1);
  }

  /* ---------- Mobile / Tablet Navigation ---------- */
  const navToggle = document.getElementById("nav-toggle");
  const mobileNav = document.getElementById("mobile-nav");
  function setMobileNav(open) {
    if (!navToggle || !mobileNav) return;
    navToggle.setAttribute("aria-expanded", String(open));
    navToggle.setAttribute("aria-label", open ? "Close menu" : "Open menu");
    mobileNav.hidden = !open;
    document.body.classList.toggle("nav-open", open);
  }
  if (navToggle && mobileNav) {
    navToggle.addEventListener("click", () => {
      setMobileNav(navToggle.getAttribute("aria-expanded") !== "true");
    });
    for (const link of mobileNav.querySelectorAll("a")) {
      link.addEventListener("click", () => setMobileNav(false));
    }
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && !mobileNav.hidden) {
        setMobileNav(false);
        navToggle.focus();
      }
    });
    window.addEventListener("resize", () => {
      if (window.innerWidth > 960 && !mobileNav.hidden) setMobileNav(false);
    });
  }

  /* ---------- Active category link highlight ---------- */
  const navLinks = Array.from(document.querySelectorAll('.nav-links a[href^="#"], .mobile-nav a[href^="#"]'));
  function updateActiveNav() {
    const mid = window.scrollY + window.innerHeight * 0.35;
    let activeId = "";
    for (const scene of scenes) {
      if (!scene.el.id) continue;
      const top = window.scrollY + scene.el.getBoundingClientRect().top;
      if (mid >= top) activeId = scene.el.id;
    }
    for (const link of navLinks) {
      const target = link.getAttribute("href")?.slice(1) || "";
      link.classList.toggle("is-current", Boolean(activeId) && target === activeId);
    }
  }

  /* ---------- Header and footer ---------- */
  if (header) {
    const updateHeader = () => {
      header.classList.toggle("is-scrolled", window.scrollY > 8);
      updateActiveNav();
    };
    updateHeader();
    window.addEventListener("scroll", updateHeader, { passive: true });
  }

  const year = document.getElementById("year");
  if (year) year.textContent = String(new Date().getFullYear());
})();

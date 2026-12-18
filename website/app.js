// Axis Pivot (scroll-up realignment) and Split Pulse (facet shear) from the
// Stitch homepage screen. Phase 0 = scattered glyphs, 1 = one upright axis.
(() => {
  "use strict";

  const SCATTER = [
    { dx: -4, dy: -16, deg: -22 },
    { dx: -6, dy: 34, deg: 26 },
    { dx: 8, dy: -54, deg: -30 },
    { dx: 0, dy: 76, deg: 34 },
    { dx: -10, dy: -98, deg: -38 },
    { dx: 10, dy: 120, deg: 42 },
    { dx: 14, dy: -142, deg: -46 }
  ];

  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const glyphs = Array.from(document.querySelectorAll(".glyph"));
  const slider = document.getElementById("phase-slider");
  const readout = document.getElementById("phase-readout");
  const axisLine = document.getElementById("axis-line");
  const chips = Array.from(document.querySelectorAll(".chip[data-phase]"));
  let phase = 0;

  function apply(p) {
    phase = Math.min(1, Math.max(0, p));
    if (slider) slider.value = String(Math.round(phase * 100));
    if (readout) {
      readout.textContent = phase <= 0.02
        ? "State: disordered · scroll up to align"
        : phase >= 0.98
          ? "State: unified axis"
          : `State: converging · ±${Math.round(142 * (1 - phase))}px / ±${Math.round(46 * (1 - phase))}°`;
    }
    if (axisLine) axisLine.setAttribute("opacity", (0.35 + 0.65 * phase).toFixed(2));
    const t = 1 - Math.pow(phase, 1.35);
    glyphs.forEach((g, i) => {
      const s = SCATTER[i];
      g.style.transform = `translate(${(s.dx * t).toFixed(2)}px, ${(s.dy * t).toFixed(2)}px) rotate(${(s.deg * t).toFixed(2)}deg)`;
    });
    chips.forEach((c) => c.setAttribute("aria-pressed", String(Math.abs(phase - parseFloat(c.dataset.phase)) < 0.04)));
  }

  document.querySelectorAll("[data-phase]").forEach((el) => {
    el.addEventListener("click", () => apply(parseFloat(el.dataset.phase)));
  });
  if (slider) slider.addEventListener("input", () => apply(slider.value / 100));

  if (!reduceMotion) {
    window.addEventListener("wheel", (e) => {
      if (Math.abs(e.deltaY) < 1) return;
      apply(phase - e.deltaY / 420);
    }, { passive: true });
    let lastY = window.scrollY;
    window.addEventListener("scroll", () => {
      const dy = lastY - window.scrollY;
      lastY = window.scrollY;
      if (Math.abs(dy) >= 1) apply(phase + dy / 360);
    }, { passive: true });
  }
  apply(reduceMotion ? 1 : 0);

  const stage = document.getElementById("pulse-stage");
  const btn = document.getElementById("pulse-btn");
  const status = document.getElementById("pulse-status");
  let timer = 0;
  function pulse() {
    if (!stage) return;
    clearTimeout(timer);
    stage.classList.add("is-pulsing");
    if (status) status.textContent = "Ignition · ±2.5px facet shear";
    timer = setTimeout(() => {
      stage.classList.remove("is-pulsing");
      if (status) status.textContent = "Rest state · click the mark";
    }, 420);
  }
  if (stage) stage.addEventListener("click", pulse);
  if (btn) btn.addEventListener("click", pulse);
  // Theme preview: restyles the mock window only; the page keeps the 39 palette.
  const data = document.getElementById("theme-data");
  const preview = document.getElementById("theme-preview");
  const themes = data ? JSON.parse(data.textContent) : {};
  const nameEl = document.getElementById("tp-name");
  const descEl = document.getElementById("tp-desc");
  const themeChips = Array.from(document.querySelectorAll(".theme-chip"));
  function showTheme(id) {
    const t = themes[id];
    if (!t || !preview) return;
    const set = (k, v) => preview.style.setProperty(k, v);
    set("--tp-bg", t.bg); set("--tp-surface", t.surface); set("--tp-text", t.text);
    set("--tp-muted", t.muted); set("--tp-border", t.border);
    set("--tp-accent", t.accent); set("--tp-accent-2", t["accent-2"]);
    const branded = id === "syncify";
    set("--tp-logo-a", branded ? "#ef4444" : t.accent);
    set("--tp-logo-b", branded ? "#38bdf8" : t["accent-2"]);
    set("--tp-seam", branded ? "#f8fafc" : t.bg);
    if (nameEl) nameEl.textContent = t.name;
    if (descEl) descEl.textContent = t.desc;
    themeChips.forEach((c) => c.setAttribute("aria-checked", String(c.dataset.theme === id)));
  }
  themeChips.forEach((c) => c.addEventListener("click", () => showTheme(c.dataset.theme)));
  showTheme("syncify");
})();

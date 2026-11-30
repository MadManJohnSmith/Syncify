(() => {
  "use strict";

  const THEMES = {
    tinta: {
      name: "Ink",
      description: "Monochrome. The only color comes from the cover art."
    },
    camaleon: {
      name: "Chameleon",
      description: "Deep violet and mint. The interface shifts with the music."
    },
    consola: {
      name: "Console",
      description: "Amber on charcoal, like a terminal that learned to sing."
    },
    riso: {
      name: "Riso",
      description: "Warm paper with blue and pink inks. Bright, printed, alive."
    },
    spotify: {
      name: "Spotify",
      description: "Vibrant green on jet black."
    },
    apple_music: {
      name: "Apple Music",
      description: "Crimson red on polished midnight gray."
    },
    tidal: {
      name: "Tidal",
      description: "High-resolution cyan on pure black."
    },
    qobuz: {
      name: "Qobuz",
      description: "Deep audiophile blue on dark sapphire."
    },
    deezer: {
      name: "Deezer",
      description: "Dynamic neon purple on charcoal."
    },
    soundcloud: {
      name: "SoundCloud",
      description: "Warm orange on matte carbon."
    }
  };

  const STORAGE_KEY = "syncify.site.theme";
  const DEFAULT_THEME = "tinta";

  const root = document.documentElement;
  const select = document.getElementById("theme-select");
  const themeName = document.getElementById("theme-name");
  const themeDescription = document.getElementById("theme-description");
  const chips = Array.from(document.querySelectorAll(".theme-chip"));
  const metaThemeColor = document.querySelector('meta[name="theme-color"]');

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
    select.addEventListener("change", (event) => {
      applyTheme(event.target.value, true);
    });
  }

  for (const chip of chips) {
    chip.addEventListener("click", () => {
      applyTheme(chip.dataset.theme, true);
    });
  }

  const header = document.querySelector(".site-header");
  if (header) {
    const updateHeader = () => header.classList.toggle("is-scrolled", window.scrollY > 8);
    updateHeader();
    window.addEventListener("scroll", updateHeader, { passive: true });
  }

  const year = document.getElementById("year");
  if (year) year.textContent = String(new Date().getFullYear());
})();

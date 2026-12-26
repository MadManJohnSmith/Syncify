// Dynamic accent (cover-art colors, #791): derives from the cover color an accent
// that stays legible on the theme being used.
//
// Rules the result obeys (WCAG 2.x AA, with a margin so that rounding to 8 bits
// and tint variations do not drop it below the threshold):
//   · accent vs. every surface of the theme: ≥ 3:1 (controls).
//   · text on the accent (--on-accent): ≥ 4.5:1 (normal text).
// The cover's hue and chroma are preserved; only the lightness moves, the minimum
// needed. A cover without color (white, black, gray) returns null: the theme keeps
// its own accent.
import {
  compositeOver,
  contrastRatio,
  oklchToRgbFitted,
  parseColor,
  rgbToHex,
  rgbToOklch,
  roundRgb,
  type Rgb,
} from "./colorContrast";

export interface DynamicAccent {
  accent: string;
  accentHover: string;
  accentSoft: string;
  onAccent: string;
  /** Only for themes whose progress bar uses the accent. */
  prog?: string;
}

interface ThemePalette {
  /** [background, surface 1, surface 2, shell, highest] as CSS colors; the hue is the cover's (Chameleon). */
  surfaces: (hue: number) => string[];
  /** The theme's own text color on the accent: preferred if it has contrast. */
  onAccent: string;
  /** Whether the theme paints `--prog` with the accent (and not with another ink). */
  progIsAccent: boolean;
}

const solid = (bg: string, s1: string, s2: string, shell: string, highest = s2): ThemePalette["surfaces"] =>
  () => [bg, s1, s2, shell, highest];

/** Mirror of the tokens in styles/main.css; `dynamicAccent.spec.ts` checks they match. */
export const THEME_PALETTES: Record<string, ThemePalette> = {
  syncify: { surfaces: solid("#0f172a", "#1e293b", "#2a3649", "#141318", "#334155"), onAccent: "#000000", progIsAccent: true },
  tinta: { surfaces: solid("#111113", "#1d1d21", "#26262b", "#17171a", "#303036"), onAccent: "#111318", progIsAccent: true },
  camaleon: {
    surfaces: (h) => [
      `oklch(0.16 0.022 ${h})`,
      `oklch(0.205 0.032 ${h})`,
      `oklch(0.265 0.05 ${h})`,
      `oklch(0.145 0.02 ${h})`,
      `oklch(0.265 0.05 ${h})`,
    ],
    onAccent: "#0a0a0b",
    progIsAccent: false,
  },
  consola: {
    surfaces: solid("#0c0c0f", "rgba(255, 255, 255, 0.045)", "rgba(255, 255, 255, 0.09)", "#0c0c0f"),
    onAccent: "#221503",
    progIsAccent: true,
  },
  riso: { surfaces: solid("#f5efe3", "#fffaf0", "#f1e7d7", "#efe6d6"), onAccent: "#fffaf0", progIsAccent: false },
  spotify: { surfaces: solid("#101713", "#19241c", "#263b2b", "#0b110e"), onAccent: "#06120a", progIsAccent: true },
  apple_music: { surfaces: solid("#171014", "#261a22", "#382632", "#110d11"), onAccent: "#23070d", progIsAccent: true },
  tidal: { surfaces: solid("#071619", "#10272b", "#1a3b40", "#061012"), onAccent: "#042124", progIsAccent: true },
  qobuz: { surfaces: solid("#0c1427", "#172542", "#22365d", "#090f20"), onAccent: "#081736", progIsAccent: true },
  deezer: { surfaces: solid("#181022", "#271a38", "#392650", "#120c1b"), onAccent: "#220d32", progIsAccent: true },
  soundcloud: { surfaces: solid("#20140e", "#302017", "#493022", "#180f0b"), onAccent: "#2c1105", progIsAccent: true },
};

/** WCAG thresholds plus a margin for the 8-bit rounding and the tint variation. */
const CONTROL_TARGET = 3.3;
const TEXT_TARGET = 4.8;
/** Below this OKLCH chroma the cover has no color (white, black, grays). */
const MIN_COVER_CHROMA = 0.03;
const ACCENT_CHROMA_RANGE: [number, number] = [0.09, 0.2];
const SOFT_ALPHA = 0.14;
const BLACK: Rgb = { r: 0, g: 0, b: 0 };
const WHITE: Rgb = { r: 255, g: 255, b: 255 };

function opaqueSurfaces(palette: ThemePalette, hue: number): Rgb[] {
  const [bgCss, ...rest] = palette.surfaces(hue);
  const bg = parseColor(bgCss) as Rgb;
  return [bg, ...rest.map((css) => compositeOver(parseColor(css) as Rgb, bg))];
}

function minContrast(color: Rgb, against: Rgb[]): number {
  return Math.min(...against.map((s) => contrastRatio(color, s)));
}

/** Text color for the accent: the theme's own if it has contrast, else black or white. */
function pickOnAccent(accent: Rgb, preferred: Rgb): Rgb | null {
  if (contrastRatio(preferred, accent) >= TEXT_TARGET) return preferred;
  const best = contrastRatio(BLACK, accent) >= contrastRatio(WHITE, accent) ? BLACK : WHITE;
  return contrastRatio(best, accent) >= TEXT_TARGET ? best : null;
}

function solveAt(lightness: number, chroma: number, hue: number, surfaces: Rgb[], preferred: Rgb) {
  const accent = roundRgb(oklchToRgbFitted(lightness, chroma, hue));
  if (minContrast(accent, surfaces) < CONTROL_TARGET) return null;
  const onAccent = pickOnAccent(accent, preferred);
  return onAccent ? { accent, onAccent } : null;
}

/** Candidate lightnesses ordered by distance from the cover's, between 0.05 and 0.98. */
function lightnessCandidates(target: number): number[] {
  const out: number[] = [];
  for (let l = 0.05; l <= 0.98; l += 0.005) out.push(l);
  return out.sort((a, b) => Math.abs(a - target) - Math.abs(b - target));
}

export function computeDynamicAccent(themeId: string, cover: Rgb | null): DynamicAccent | null {
  const palette = THEME_PALETTES[themeId];
  if (!palette || !cover) return null;
  const lch = rgbToOklch(cover);
  if (lch.c < MIN_COVER_CHROMA) return null;

  const surfaces = opaqueSurfaces(palette, lch.h);
  const preferred = parseColor(palette.onAccent) as Rgb;
  const chroma = Math.min(ACCENT_CHROMA_RANGE[1], Math.max(ACCENT_CHROMA_RANGE[0], lch.c));

  let solved: { accent: Rgb; onAccent: Rgb } | null = null;
  let solvedL = lch.l;
  for (const l of lightnessCandidates(lch.l)) {
    solved = solveAt(l, chroma, lch.h, surfaces, preferred);
    if (solved) {
      solvedL = l;
      break;
    }
  }
  if (!solved) return null;
  const { accent, onAccent } = solved;

  // Hover: a step that improves the text's contrast; if it does not fit, the accent itself.
  const towardLight = relativeDark(onAccent);
  let hover = accent;
  for (const step of [0.05, 0.035, 0.02]) {
    for (const dir of [towardLight ? 1 : -1, towardLight ? -1 : 1]) {
      const candidate = roundRgb(oklchToRgbFitted(solvedL + dir * step, chroma, lch.h));
      if (minContrast(candidate, surfaces) >= CONTROL_TARGET && contrastRatio(onAccent, candidate) >= TEXT_TARGET) {
        hover = candidate;
        break;
      }
    }
    if (hover !== accent) break;
  }

  const hex = rgbToHex(accent);
  return {
    accent: hex,
    accentHover: rgbToHex(hover),
    accentSoft: `rgba(${accent.r}, ${accent.g}, ${accent.b}, ${SOFT_ALPHA})`,
    onAccent: rgbToHex(onAccent),
    ...(palette.progIsAccent ? { prog: hex } : {}),
  };
}

function relativeDark(color: Rgb): boolean {
  return color.r + color.g + color.b < 3 * 128;
}

const CSS_VARS = ["--accent", "--accent-hover", "--accent-soft", "--on-accent", "--prog"] as const;

/** Writes (or, with `null`, removes) the overrides on `root`; inline beats every theme block. */
export function applyDynamicAccent(root: HTMLElement, accent: DynamicAccent | null): void {
  const values: Record<(typeof CSS_VARS)[number], string | undefined> = {
    "--accent": accent?.accent,
    "--accent-hover": accent?.accentHover,
    "--accent-soft": accent?.accentSoft,
    "--on-accent": accent?.onAccent,
    "--prog": accent?.prog,
  };
  for (const name of CSS_VARS) {
    const value = values[name];
    if (value) root.style.setProperty(name, value);
    else root.style.removeProperty(name);
  }
}

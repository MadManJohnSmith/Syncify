// Color and WCAG contrast utilities (sRGB, OKLCH). Pure and free of DOM access.

/** sRGB channels in 0–255 (can be fractional); `a` in 0–1 (default 1). */
export interface Rgb {
  r: number;
  g: number;
  b: number;
  a?: number;
}

export interface Oklch {
  l: number;
  c: number;
  /** Degrees, 0–360. */
  h: number;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

function toLinear(channel255: number): number {
  const c = channel255 / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function fromLinear(linear: number): number {
  const c = linear <= 0.0031308 ? linear * 12.92 : 1.055 * linear ** (1 / 2.4) - 0.055;
  return c * 255;
}

/** WCAG 2.x relative luminance (0 = black, 1 = white). Ignores alpha. */
export function relativeLuminance(color: Rgb): number {
  return 0.2126 * toLinear(color.r) + 0.7152 * toLinear(color.g) + 0.0722 * toLinear(color.b);
}

/** WCAG contrast ratio between two opaque colors (1–21). */
export function contrastRatio(a: Rgb, b: Rgb): number {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

/** Composites `top` (with its alpha) over the opaque `base`. */
export function compositeOver(top: Rgb, base: Rgb): Rgb {
  const a = top.a ?? 1;
  return {
    r: top.r * a + base.r * (1 - a),
    g: top.g * a + base.g * (1 - a),
    b: top.b * a + base.b * (1 - a),
  };
}

export function roundRgb(color: Rgb): Rgb {
  return {
    r: clamp(Math.round(color.r), 0, 255),
    g: clamp(Math.round(color.g), 0, 255),
    b: clamp(Math.round(color.b), 0, 255),
  };
}

export function rgbToHex(color: Rgb): string {
  const { r, g, b } = roundRgb(color);
  return `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

export function rgbToOklch(color: Rgb): Oklch {
  const r = toLinear(color.r);
  const g = toLinear(color.g);
  const b = toLinear(color.b);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  const c = Math.hypot(A, B);
  let h = (Math.atan2(B, A) * 180) / Math.PI;
  if (h < 0) h += 360;
  return { l: L, c, h };
}

/** OKLCH → sRGB without clipping (out-of-gamut channels fall outside 0–255). */
function oklchToRgbRaw({ l: L, c, h }: Oklch): Rgb {
  const hr = (h * Math.PI) / 180;
  const A = c * Math.cos(hr);
  const B = c * Math.sin(hr);
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  return {
    r: fromLinear(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    g: fromLinear(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    b: fromLinear(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
  };
}

function inGamut(color: Rgb): boolean {
  const eps = 0.5;
  return [color.r, color.g, color.b].every((v) => v >= -eps && v <= 255 + eps);
}

/** OKLCH → sRGB; clamps each channel (the color is assumed to be in gamut). */
export function oklchToRgb(color: Oklch): Rgb {
  const raw = oklchToRgbRaw(color);
  return { r: clamp(raw.r, 0, 255), g: clamp(raw.g, 0, 255), b: clamp(raw.b, 0, 255) };
}

/**
 * Converts to sRGB at lightness `l` and hue `h`, reducing chroma (never above
 * `maxChroma`) until the color fits the gamut. Keeps the hue instead of
 * distorting it by clipping channels.
 */
export function oklchToRgbFitted(l: number, maxChroma: number, h: number): Rgb {
  const first = oklchToRgbRaw({ l, c: maxChroma, h });
  if (inGamut(first)) return oklchToRgb({ l, c: maxChroma, h });
  let lo = 0;
  let hi = maxChroma;
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    if (inGamut(oklchToRgbRaw({ l, c: mid, h }))) lo = mid;
    else hi = mid;
  }
  return oklchToRgb({ l, c: lo, h });
}

/**
 * Parses `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()/rgba()` and `oklch()` with
 * already-resolved numeric arguments. Returns `null` if it does not recognize it.
 */
export function parseColor(input: string): Rgb | null {
  const value = input.trim().toLowerCase();
  const hex = /^#([0-9a-f]{3,8})$/.exec(value);
  if (hex) {
    let digits = hex[1];
    if (digits.length === 3 || digits.length === 4) {
      digits = [...digits].map((d) => d + d).join("");
    }
    if (digits.length !== 6 && digits.length !== 8) return null;
    const color: Rgb = {
      r: parseInt(digits.slice(0, 2), 16),
      g: parseInt(digits.slice(2, 4), 16),
      b: parseInt(digits.slice(4, 6), 16),
    };
    if (digits.length === 8) color.a = parseInt(digits.slice(6, 8), 16) / 255;
    return color;
  }
  const rgb = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)(?:\s*[,/]\s*([\d.]+)(%?))?\s*\)$/.exec(value);
  if (rgb) {
    const color: Rgb = { r: Number(rgb[1]), g: Number(rgb[2]), b: Number(rgb[3]) };
    if (rgb[4] !== undefined) color.a = rgb[5] ? Number(rgb[4]) / 100 : Number(rgb[4]);
    return color;
  }
  const ok = /^oklch\(\s*([\d.]+)\s+([\d.]+)\s+([\d.]+)(?:\s*\/\s*([\d.]+)(%?))?\s*\)$/.exec(value);
  if (ok) {
    const color = oklchToRgb({ l: Number(ok[1]), c: Number(ok[2]), h: Number(ok[3]) });
    if (ok[4] !== undefined) color.a = ok[5] ? Number(ok[4]) / 100 : Number(ok[4]);
    return color;
  }
  return null;
}

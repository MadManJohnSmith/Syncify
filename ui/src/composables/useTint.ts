// Chameleon tint: extracts the dominant hue from the cover art and publishes it
// as --tint-h (hue) and --tint-k (intensity) on <html>.
import { ref } from "vue";
import { setCoverColor } from "./useDynamicAccent";
import type { Rgb } from "@/utils/colorContrast";

interface CoverColor {
  hue: number;
  /** Saturation-weighted mean color; `null` if the cover has no color (white, black, grays). */
  color: Rgb | null;
}

const coverCache = new Map<string, CoverColor>();
const DEFAULT_HUE = 340;

export const tintIntensity = ref(1);

function loadIntensity() {
  try {
    const v = localStorage.getItem("syncify.tint");
    if (v !== null) tintIntensity.value = Math.min(1, Math.max(0, Number(v) || 0));
    // Apply the persisted intensity to the DOM: without this, after an app
    // restart the tokens would use --tint-k: 1 until a cover art restored the tint.
    document.documentElement.style.setProperty("--tint-k", String(tintIntensity.value));
  } catch {
    /* no storage: default intensity */
  }
}
loadIntensity();

export function setTintIntensity(k: number) {
  tintIntensity.value = Math.min(1, Math.max(0, k));
  document.documentElement.style.setProperty("--tint-k", String(tintIntensity.value));
  try {
    localStorage.setItem("syncify.tint", String(tintIntensity.value));
  } catch {
    /* noop */
  }
}

function hueFromRgb(r: number, g: number, b: number): number {
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const d = max - min;
  if (d === 0) return DEFAULT_HUE;
  let h: number;
  if (max === r) h = ((g - b) / d) % 6;
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  h *= 60;
  if (h < 0) h += 360;
  return h;
}

function extractCover(url: string): Promise<CoverColor> {
  const fallback: CoverColor = { hue: DEFAULT_HUE, color: null };
  return new Promise((resolve) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      try {
        const c = document.createElement("canvas");
        c.width = 24;
        c.height = 24;
        const ctx = c.getContext("2d", { willReadFrequently: true });
        if (!ctx) {
          resolve(fallback);
          return;
        }
        ctx.drawImage(img, 0, 0, 24, 24);
        const data = ctx.getImageData(0, 0, 24, 24).data;
        let sumSin = 0;
        let sumCos = 0;
        let weight = 0;
        let sumR = 0;
        let sumG = 0;
        let sumB = 0;
        for (let i = 0; i < data.length; i += 4) {
          const r = data[i] / 255;
          const g = data[i + 1] / 255;
          const b = data[i + 2] / 255;
          const max = Math.max(r, g, b);
          const min = Math.min(r, g, b);
          const sat = max === 0 ? 0 : (max - min) / max;
          const w = sat * sat;
          if (w < 0.02) continue;
          const h = (hueFromRgb(r, g, b) * Math.PI) / 180;
          sumSin += Math.sin(h) * w;
          sumCos += Math.cos(h) * w;
          weight += w;
          sumR += data[i] * w;
          sumG += data[i + 1] * w;
          sumB += data[i + 2] * w;
        }
        if (weight === 0) {
          resolve(fallback);
          return;
        }
        let h = (Math.atan2(sumSin, sumCos) * 180) / Math.PI;
        if (h < 0) h += 360;
        resolve({ hue: h, color: { r: sumR / weight, g: sumG / weight, b: sumB / weight } });
      } catch {
        resolve(fallback);
      }
    };
    img.onerror = () => resolve(fallback);
    img.src = url;
  });
}

let lastUrl: string | null = null;

export async function applyTintFromCover(url: string | null | undefined) {
  if (!url) {
    resetTint();
    return;
  }
  if (url === lastUrl) return;
  lastUrl = url;
  let cover = coverCache.get(url);
  if (cover === undefined) {
    cover = await extractCover(url);
    coverCache.set(url, cover);
  }
  // A newer cover (or a reset) arrived while this one was being decoded.
  if (url !== lastUrl) return;
  const { hue } = cover;
  setCoverColor(cover.color);
  document.documentElement.style.setProperty("--tint-h", hue.toFixed(1));
  document.documentElement.style.setProperty("--tint-k", String(tintIntensity.value));
}

export function resetTint() {
  lastUrl = null;
  setCoverColor(null);
  document.documentElement.style.removeProperty("--tint-h");
  document.documentElement.style.removeProperty("--tint-k");
}

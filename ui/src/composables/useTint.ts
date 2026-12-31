// Chameleon tint: extracts the dominant hue from the cover art and publishes it
// as --tint-h (hue) and --tint-k (intensity) on <html>.
import { formatActionError } from './useActionError'
import { ref } from "vue";
import { invokeCommand } from "@/api/tauri";
import { saveSetting } from "@/api/settings";
import { setCoverColor } from "./useDynamicAccent";
import type { Rgb } from "@/utils/colorContrast";

export interface CoverColor {
  hue: number;
  /** Dominant-hue color; `null` if the cover has no color (white, black, grays). */
  color: Rgb | null;
}

const DEFAULT_HUE = 340;
/** Side of the square the cover is shrunk to before reading its pixels. */
const SAMPLE = 24;
/** A cover that does not load (or does not answer) in this time counts as unreadable. */
export const COVER_LOAD_TIMEOUT_MS = 8000;
/** Cached colors expire: a cover replaced on disk keeps its URL, so the cache cannot be forever. */
export const COVER_CACHE_TTL_MS = 10 * 60 * 1000;
const COVER_CACHE_MAX = 200;
const VIDEO_URL = /\.(?:mp4|m4v|webm|mov)(?:[?#].*)?$/i;
const HUE_BUCKETS = 12;

const coverCache = new Map<string, { cover: CoverColor; at: number }>();

function cachedCover(url: string): CoverColor | undefined {
  const hit = coverCache.get(url);
  if (!hit) return undefined;
  if (Date.now() - hit.at > COVER_CACHE_TTL_MS) {
    coverCache.delete(url);
    return undefined;
  }
  return hit.cover;
}

function storeCover(url: string, cover: CoverColor) {
  if (coverCache.size >= COVER_CACHE_MAX) {
    const oldest = coverCache.keys().next().value;
    if (oldest !== undefined) coverCache.delete(oldest);
  }
  coverCache.set(url, { cover, at: Date.now() });
}

export function clearCoverCache() {
  coverCache.clear();
}

export const TINT_STORAGE_KEY = "syncify.tint";
export const DEFAULT_TINT_INTENSITY = 1;

function parseTintIntensity(value: unknown): number | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) return null;
  return Math.min(1, Math.max(0, parsed));
}

function applyTintIntensityToDom(intensity: number): void {
  if (typeof document === "undefined" || !document.documentElement) return;
  document.documentElement.style.setProperty("--tint-k", String(intensity));
}

export const tintIntensity = ref(DEFAULT_TINT_INTENSITY);

function loadIntensity() {
  try {
    const v = typeof localStorage !== "undefined" ? localStorage.getItem(TINT_STORAGE_KEY) : null;
    tintIntensity.value = parseTintIntensity(v) ?? DEFAULT_TINT_INTENSITY;
    // Apply the persisted intensity to the DOM: without this, after an app
    // restart the tokens would use --tint-k: 1 until a cover art restored the tint.
    applyTintIntensityToDom(tintIntensity.value);
  } catch {
    /* no storage: default intensity */
  }
}
loadIntensity();

/** Resolves to false when the saved value could not be read. */
export async function syncFromBackend(): Promise<boolean> {
  try {
    const res = await invokeCommand<Record<string, string>>("get_kv_settings", {
      keys: [TINT_STORAGE_KEY],
    });
    const raw = res && typeof res === "object" ? res[TINT_STORAGE_KEY] : undefined;
    const nextIntensity = parseTintIntensity(raw) ?? DEFAULT_TINT_INTENSITY;
    tintIntensity.value = nextIntensity;
    applyTintIntensityToDom(nextIntensity);
    try {
      if (typeof localStorage !== "undefined") {
        localStorage.setItem(TINT_STORAGE_KEY, String(nextIntensity));
      }
    } catch {
      /* noop */
    }
  } catch (err) {
    console.debug("[useTint] Could not sync tint intensity from backend:", err);
    return false;
  }
  return true;
}

if (typeof window !== "undefined") {
  queueMicrotask(() => {
    void syncFromBackend();
  });
}

export function setTintIntensity(k: number) {
  const next = Number.isFinite(k) ? Math.min(1, Math.max(0, k)) : DEFAULT_TINT_INTENSITY;
  tintIntensity.value = next;
  applyTintIntensityToDom(next);
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(TINT_STORAGE_KEY, String(next));
    }
  } catch {
    /* noop */
  }
  void saveSetting(TINT_STORAGE_KEY, String(next)).catch((err) => {
    console.debug("[useTint] Error saving tint intensity to backend:", err);
  });
}

export function useTint() {
  return {
    tintIntensity,
    setTintIntensity,
    syncFromBackend,
  };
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

/**
 * Hue (circular mean, drives the Chameleon tint) and dominant-hue color
 * (drives the dynamic accent) from RGBA pixels. The color is the saturation-
 * weighted mean of the strongest hue region, not of the whole cover: averaging
 * a red and a cyan half yields gray and the accent would be dropped for a cover
 * that is anything but colorless. `color: null` only when no pixel has color.
 */
export function dominantCoverColor(data: ArrayLike<number>): CoverColor {
  const buckets = new Array<number>(HUE_BUCKETS).fill(0);
  const pixels: Array<{ bucket: number; w: number; r: number; g: number; b: number }> = [];
  let sumSin = 0;
  let sumCos = 0;
  let weight = 0;
  for (let i = 0; i + 3 < data.length; i += 4) {
    const r = data[i] / 255;
    const g = data[i + 1] / 255;
    const b = data[i + 2] / 255;
    const max = Math.max(r, g, b);
    const min = Math.min(r, g, b);
    const sat = max === 0 ? 0 : (max - min) / max;
    const w = sat * sat;
    if (w < 0.02) continue;
    const hueDeg = hueFromRgb(r, g, b);
    const h = (hueDeg * Math.PI) / 180;
    sumSin += Math.sin(h) * w;
    sumCos += Math.cos(h) * w;
    weight += w;
    const bucket = Math.min(HUE_BUCKETS - 1, Math.floor(hueDeg / (360 / HUE_BUCKETS)));
    buckets[bucket] += w;
    pixels.push({ bucket, w, r: data[i], g: data[i + 1], b: data[i + 2] });
  }
  if (weight === 0) return { hue: DEFAULT_HUE, color: null };

  let hue = (Math.atan2(sumSin, sumCos) * 180) / Math.PI;
  if (hue < 0) hue += 360;

  // Strongest window of three adjacent hue buckets (wrapping around the circle).
  let bestStart = 0;
  let bestWeight = -1;
  for (let start = 0; start < HUE_BUCKETS; start++) {
    const sum = buckets[start] + buckets[(start + 1) % HUE_BUCKETS] + buckets[(start + 2) % HUE_BUCKETS];
    if (sum > bestWeight) {
      bestWeight = sum;
      bestStart = start;
    }
  }
  let wSum = 0;
  let rSum = 0;
  let gSum = 0;
  let bSum = 0;
  for (const p of pixels) {
    if ((p.bucket - bestStart + HUE_BUCKETS) % HUE_BUCKETS > 2) continue;
    wSum += p.w;
    rSum += p.r * p.w;
    gSum += p.g * p.w;
    bSum += p.b * p.w;
  }
  return { hue, color: { r: rSum / wSum, g: gSum / wSum, b: bSum / wSum } };
}

function withTimeout<T>(work: Promise<T>, what: string): Promise<T> {
  let timer: ReturnType<typeof setTimeout>;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what}: timeout`)), COVER_LOAD_TIMEOUT_MS);
  });
  return Promise.race([work, timeout]).finally(() => clearTimeout(timer));
}

/** Loads the cover as an image, or (animated cover / video) as a video whose first frame is read. */
function loadMedia(url: string, video: boolean, crossOrigin: boolean): Promise<CanvasImageSource> {
  return withTimeout(
    new Promise<CanvasImageSource>((resolve, reject) => {
      if (video) {
        const el = document.createElement("video");
        el.muted = true;
        el.preload = "auto";
        if (crossOrigin) el.crossOrigin = "anonymous";
        el.onloadeddata = () => resolve(el);
        el.onerror = () => reject(new Error("video: load error"));
        el.src = url;
      } else {
        const img = new Image();
        if (crossOrigin) img.crossOrigin = "anonymous";
        img.onload = () => resolve(img);
        img.onerror = () => reject(new Error("image: load error"));
        img.src = url;
      }
    }),
    video ? "video" : "image",
  );
}

function readPixels(source: CanvasImageSource): Uint8ClampedArray {
  const c = document.createElement("canvas");
  c.width = SAMPLE;
  c.height = SAMPLE;
  const ctx = c.getContext("2d", { willReadFrequently: true });
  if (!ctx) throw new Error("canvas: no 2d context");
  ctx.drawImage(source, 0, 0, SAMPLE, SAMPLE);
  // Throws a SecurityError when the source taints the canvas (remote cover without CORS).
  return ctx.getImageData(0, 0, SAMPLE, SAMPLE).data;
}

async function fetchObjectUrl(url: string): Promise<string> {
  return withTimeout(
    (async () => {
      const response = await fetch(url);
      if (!response.ok) throw new Error(`fetch: HTTP ${response.status}`);
      return URL.createObjectURL(await response.blob());
    })(),
    "fetch",
  );
}

/**
 * Pixels of the cover, or `null` when it cannot be read. First the direct load;
 * if that fails (`asset:` URLs are refused as <img> by WebKitGTK, remote covers
 * without CORS headers fail or taint the canvas) the bytes are fetched into a
 * same-origin `blob:` URL, which works wherever `fetch` is allowed.
 */
async function coverPixels(url: string): Promise<Uint8ClampedArray | null> {
  const video = VIDEO_URL.test(url);
  let directError: unknown;
  try {
    return readPixels(await loadMedia(url, video, true));
  } catch (err) {
    directError = err;
  }
  let objectUrl: string | null = null;
  try {
    objectUrl = await fetchObjectUrl(url);
    return readPixels(await loadMedia(objectUrl, video, false));
  } catch (err) {
    const name = (e: unknown) => formatActionError(e);
    console.warn(`[tint] cover unreadable (${name(directError)}; ${name(err)}): theme accent used`);
    return null;
  } finally {
    if (objectUrl) URL.revokeObjectURL(objectUrl);
  }
}

/** `null` = the cover could not be read now (transient or not): the caller must not cache it. */
async function extractCover(url: string): Promise<CoverColor | null> {
  const pixels = await coverPixels(url);
  if (!pixels) return null;
  const cover = dominantCoverColor(pixels);
  if (!cover.color) console.debug("[tint] cover without color: theme accent used");
  return cover;
}

let lastUrl: string | null = null;

export async function applyTintFromCover(url: string | null | undefined) {
  if (!url) {
    resetTint();
    return;
  }
  if (url === lastUrl) return;
  lastUrl = url;
  let cover = cachedCover(url);
  if (cover === undefined) {
    // No color of its own yet: never keep the previous track's while this one decodes.
    setCoverColor(null);
    const extracted = await extractCover(url);
    // A newer cover (or a reset) arrived while this one was being decoded.
    if (url !== lastUrl) return;
    if (extracted) storeCover(url, extracted);
    // A failed read is not cached (it may be transient) and can be retried.
    else lastUrl = null;
    cover = extracted ?? { hue: DEFAULT_HUE, color: null };
  }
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

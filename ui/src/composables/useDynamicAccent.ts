// "Dynamic cover color" (#791): while the toggle is on, the accent of ANY theme
// (default and service ones) comes from the playing cover art, adjusted for
// contrast against that theme (utils/dynamicAccent.ts).
import { shallowRef, watch } from "vue";
import type { Rgb } from "@/utils/colorContrast";
import { applyDynamicAccent, computeDynamicAccent } from "@/utils/dynamicAccent";
import { useTheme } from "./useTheme";

/** Dominant color of the playing cover; `null` without a track or without color. */
export const coverColor = shallowRef<Rgb | null>(null);

export function setCoverColor(color: Rgb | null) {
  coverColor.value = color;
}

let stop: (() => void) | null = null;

/** Starts the sync (idempotent). Returns a function that stops it and clears the overrides. */
export function startDynamicAccent(): () => void {
  if (!stop) {
    const { current, dynamicCoverEnabled } = useTheme();
    const stopWatch = watch(
      [current, dynamicCoverEnabled, coverColor],
      ([theme, enabled, cover]) => {
        if (typeof document === "undefined" || !document.documentElement) return;
        applyDynamicAccent(document.documentElement, enabled ? computeDynamicAccent(theme, cover) : null);
      },
      { immediate: true, flush: "sync" },
    );
    stop = () => {
      stopWatch();
      if (typeof document !== "undefined" && document.documentElement) {
        applyDynamicAccent(document.documentElement, null);
      }
      stop = null;
    };
  }
  return stop;
}

// Reads the REAL theme tokens from src/styles/main.css and resolves them to
// sRGB, so that the contrast tests fail when someone changes a theme.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { compositeOver, parseColor, type Rgb } from "@/utils/colorContrast";

const CSS = readFileSync(resolve(__dirname, "../../styles/main.css"), "utf8");

function parseDeclarations(body: string): Map<string, string> {
  const out = new Map<string, string>();
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out.set(m[1], m[2].trim());
  return out;
}

const CSS_BLOCKS: ReadonlyArray<{ selector: string; body: string }> = [
  ...CSS.matchAll(/([^{}]+)\{([^{}]*)\}/g),
].map(([, selector, body]) => ({ selector, body }));

const ROOT_VARS: ReadonlyMap<string, string> = (() => {
  const base = CSS_BLOCKS.find((b) => b.selector.includes(":root"));
  return base ? parseDeclarations(base.body) : new Map();
})();

const THEME_VARS_CACHE = new Map<string, ReadonlyMap<string, string>>();

function cachedThemeVars(themeId: string): ReadonlyMap<string, string> {
  const cached = THEME_VARS_CACHE.get(themeId);
  if (cached) return cached;

  if (themeId === "camaleon") {
    THEME_VARS_CACHE.set(themeId, ROOT_VARS);
    return ROOT_VARS;
  }

  const own = CSS_BLOCKS.find(
    (b) =>
      !b.selector.includes(":root") &&
      b.selector.includes(`[data-theme="${themeId}"]`) &&
      !b.selector.includes("@custom-variant"),
  );
  if (!own) throw new Error(`main.css has no [data-theme="${themeId}"] block`);

  const vars = new Map(ROOT_VARS);
  for (const [k, v] of parseDeclarations(own.body)) vars.set(k, v);
  THEME_VARS_CACHE.set(themeId, vars);
  return vars;
}

/** Tokens declared for a theme: the base block (:root, Chameleon) plus its own. */
export function themeVars(themeId: string): Map<string, string> {
  return new Map(cachedThemeVars(themeId));
}

function lookupVar(
  name: string,
  vars: ReadonlyMap<string, string>,
  overrides: Record<string, string>,
): string | undefined {
  return Object.prototype.hasOwnProperty.call(overrides, name) ? overrides[name] : vars.get(name);
}

function substitute(
  value: string,
  vars: ReadonlyMap<string, string>,
  overrides: Record<string, string>,
): string {
  let out = value;
  for (let i = 0; i < 10 && out.includes("var("); i++) {
    out = out.replace(/var\(\s*(--[\w-]+)\s*\)/g, (_, name: string) => {
      const v = lookupVar(name, vars, overrides);
      if (v === undefined) throw new Error(`undefined variable ${name}`);
      return v;
    });
  }
  return out;
}

function evalCalc(value: string): string {
  let out = value;
  for (let i = 0; i < 10 && out.includes("calc("); i++) {
    out = out.replace(/calc\(([^()]*)\)/g, (_, expr: string) => {
      if (!/^[\d\s.+\-*/]+$/.test(expr)) throw new Error(`unsupported calc(): ${expr}`);
      return String(Function(`"use strict"; return (${expr});`)());
    });
  }
  return out;
}

/** Resolves a token to an opaque color; semi-transparent tokens are composited over `over`. */
export function resolveColor(themeId: string, token: string, over?: Rgb, overrides: Record<string, string> = {}): Rgb {
  const vars = cachedThemeVars(themeId);
  const raw = lookupVar(token, vars, overrides);
  if (raw === undefined) throw new Error(`${themeId}: no ${token}`);
  const color = parseColor(evalCalc(substitute(raw, vars, overrides)));
  if (!color) throw new Error(`${themeId}: cannot parse ${token}: ${raw}`);
  return color.a !== undefined && over ? compositeOver(color, over) : color;
}

/** Every layer on which content is drawn, opaque. */
export function resolveSurfaces(
  themeId: string,
  overrides: Record<string, string> = {},
): { bg: Rgb; surface1: Rgb; surface2: Rgb; shell: Rgb; highest: Rgb } {
  const bg = resolveColor(themeId, "--bg-base", undefined, overrides);
  const over = (token: string) => resolveColor(themeId, token, bg, overrides);
  return {
    bg,
    surface1: over("--surface-1"),
    surface2: over("--surface-2"),
    shell: over("--bg-shell"),
    highest: over("--surface-highest"),
  };
}

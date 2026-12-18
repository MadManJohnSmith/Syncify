// (b) WCAG AA contrast of every theme, measured on the tokens of the REAL
// styles/main.css: if someone changes a color and it falls below the threshold,
// this fails (fix the theme, not the test).
//   · normal text: ≥ 4.5:1 · large text and controls: ≥ 3:1
import { describe, it, expect } from 'vitest'
import { readFileSync, readdirSync } from 'node:fs'
import { resolve } from 'node:path'
import { contrastRatio } from '@/utils/colorContrast'
import { THEMES } from '@/composables/useTheme'
import { resolveColor, resolveSurfaces } from '../helpers/themeTokens'

const NORMAL_TEXT = 4.5
const WHITE = { r: 255, g: 255, b: 255 }
const LARGE_TEXT_OR_CONTROL = 3

/** Chameleon recomputes its tokens from the cover's hue (--tint-h) and intensity (--tint-k). */
const CHAMELEON_HUES = Array.from({ length: 24 }, (_, i) => i * 15)
const CHAMELEON_INTENSITIES = [0, 0.5, 1]

interface Case {
  label: string
  themeId: string
  overrides: Record<string, string>
}

const CASES: Case[] = THEMES.flatMap((t): Case[] =>
  t.id === 'camaleon'
    ? CHAMELEON_INTENSITIES.flatMap((k) =>
        CHAMELEON_HUES.map((h) => ({
          label: `camaleon (tint-h ${h}, tint-k ${k})`,
          themeId: t.id,
          overrides: { '--tint-h': String(h), '--tint-k': String(k) },
        })),
      )
    : [{ label: t.id, themeId: t.id, overrides: {} }],
)

describe('WCAG AA contrast of the themes (main.css)', () => {
  it('covers the five default themes and the service ones', () => {
    const ids = new Set(CASES.map((c) => c.themeId))
    for (const id of ['syncify', 'tinta', 'camaleon', 'consola', 'riso', 'spotify', 'apple_music', 'tidal', 'qobuz', 'deezer', 'soundcloud']) {
      expect(ids.has(id)).toBe(true)
    }
  })

  it.each(CASES.map((c) => [c.label, c] as const))('%s: primary and secondary text ≥ 4.5:1 on background and surfaces', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    for (const token of ['--text-1', '--text-2']) {
      const text = resolveColor(c.themeId, token, s.bg, c.overrides)
      for (const [name, bg] of Object.entries(s)) {
        expect(contrastRatio(text, bg), `${token} over ${name}`).toBeGreaterThanOrEqual(NORMAL_TEXT)
      }
    }
  })

  it.each(CASES.map((c) => [c.label, c] as const))('%s: accent (controls) ≥ 3:1 on background and surfaces', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    for (const token of ['--accent', '--accent-hover']) {
      const accent = resolveColor(c.themeId, token, s.bg, c.overrides)
      for (const [name, bg] of Object.entries(s)) {
        expect(contrastRatio(accent, bg), `${token} over ${name}`).toBeGreaterThanOrEqual(LARGE_TEXT_OR_CONTROL)
      }
    }
  })

  it.each(CASES.map((c) => [c.label, c] as const))('%s: text on the accent button ≥ 4.5:1 (normal and hover)', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    const onAccent = resolveColor(c.themeId, '--on-accent', s.bg, c.overrides)
    for (const token of ['--accent', '--accent-hover']) {
      const accent = resolveColor(c.themeId, token, s.bg, c.overrides)
      expect(contrastRatio(onAccent, accent), `--on-accent over ${token}`).toBeGreaterThanOrEqual(NORMAL_TEXT)
    }
  })
})

// #893: the `dark:` variant paints `dark:text-white` (471 uses). It may only
// match themes whose surfaces carry white text; Riso is light paper (1.12:1).
describe('dark: variant follows the theme brightness (#893)', () => {
  const css = readFileSync(resolve(__dirname, '../../styles/main.css'), 'utf8')
  const variant = css.match(/@custom-variant\s+dark\s*\([^;]*;/)?.[0] ?? ''
  const darkThemes = new Set([...variant.matchAll(/\[data-theme="([\w-]+)"\]/g)].map((m) => m[1]))

  it('main.css declares the dark: variant by theme', () => {
    expect(darkThemes.size).toBeGreaterThan(0)
  })

  it.each(THEMES.map((t) => [t.id] as const))('%s: in dark: only if white text is legible on its surfaces', (id) => {
    const s = resolveSurfaces(id)
    const whiteLegible = Object.values(s).every((bg) => contrastRatio(WHITE, bg) >= NORMAL_TEXT)
    expect(darkThemes.has(id), `white over ${id} surfaces legible: ${whiteLegible}`).toBe(whiteLegible)
  })

  it('the shell never paints unconditional white text on hover or active items', () => {
    // The frame lives in App.vue and its pieces under components/shell/.
    const shellDir = resolve(__dirname, '../../components/shell')
    const app = [
      resolve(__dirname, '../../App.vue'),
      resolve(__dirname, '../../components/StatusBar.vue'),
      resolve(__dirname, '../../components/player/NowPlayingNavButton.vue'),
      ...readdirSync(shellDir).filter((f) => f.endsWith('.vue')).map((f) => resolve(shellDir, f)),
    ].map((file) => readFileSync(file, 'utf8')).join('\n')
    const classValues = [...app.matchAll(/(?:^|\s)(?:class|active-class)="([^"]*)"/g)].map((m) => m[1])
    const activeValues = [...app.matchAll(/(?:^|\s)active-class="([^"]*)"/g)].map((m) => m[1])
    const offenders = [
      ...classValues.flatMap((v) => v.split(/\s+/).filter((t) => /^hover:!?text-white$/.test(t))),
      ...activeValues.flatMap((v) => v.split(/\s+/).filter((t) => /^!?text-white$/.test(t))),
    ]
    expect(offenders).toEqual([])
  })
})

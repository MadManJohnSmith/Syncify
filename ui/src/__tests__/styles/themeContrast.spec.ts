// (b) WCAG AA contrast of every theme, measured on the tokens of the REAL
// styles/main.css: if someone changes a color and it falls below the threshold,
// this fails (fix the theme, not the test).
//   · normal text: ≥ 4.5:1 · large text and controls: ≥ 3:1
import { describe, it, expect } from 'vitest'
import { readFileSync, readdirSync } from 'node:fs'
import { resolve } from 'node:path'
import { compositeOver, contrastRatio } from '@/utils/colorContrast'
import { THEMES } from '@/composables/useTheme'
import { resolveColor, resolveSurfaces, themeVars } from '../helpers/themeTokens'

const NORMAL_TEXT = 4.5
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

  it.each(CASES.map((c) => [c.label, c] as const))('%s: primary, secondary, and tertiary text ≥ 4.5:1 on background and surfaces', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    for (const token of ['--text-1', '--text-2', '--text-3']) {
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

  // Eyebrows, chips, quality badges and status messages are small text.
  it.each(CASES.map((c) => [c.label, c] as const))('%s: accent ink, status, and quality colors as text ≥ 4.5:1', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    for (const token of ['--accent-ink', '--ok', '--warn', '--error', '--info', '--quality-gold', '--quality-silver']) {
      for (const [name, bg] of Object.entries(s)) {
        const color = resolveColor(c.themeId, token, bg, c.overrides)
        expect(contrastRatio(color, bg), `${token} over ${name}`).toBeGreaterThanOrEqual(NORMAL_TEXT)
      }
    }
  })

  it('--color-quality-gray resolves to a theme-aware semantic ink token', () => {
    const css = readFileSync(resolve(__dirname, '../../styles/main.css'), 'utf8')
    expect(css).toMatch(/--color-quality-gray:\s*var\(--text-[123]\);/)
  })

  // Status chips paint the color over a 10% tint of itself (`text-X bg-X/10`);
  // accent chips paint `--accent-ink` over `--accent-soft`. Both are small text.
  it.each(CASES.map((c) => [c.label, c] as const))('%s: text on tinted chips ≥ 4.5:1', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    for (const [name, bg] of Object.entries(s)) {
      for (const token of ['--ok', '--warn', '--error', '--info']) {
        const color = resolveColor(c.themeId, token, bg, c.overrides)
        const tint = compositeOver({ ...color, a: 0.1 }, bg)
        expect(contrastRatio(color, tint), `${token} on its tint over ${name}`).toBeGreaterThanOrEqual(NORMAL_TEXT)
      }
      const ink = resolveColor(c.themeId, '--accent-ink', bg, c.overrides)
      const soft = resolveColor(c.themeId, '--accent-soft', bg, c.overrides)
      expect(contrastRatio(ink, soft), `--accent-ink on --accent-soft over ${name}`).toBeGreaterThanOrEqual(NORMAL_TEXT)
    }
  })

  // WCAG 1.4.11: the favorite heart and the outline of a field are the only cue.
  it.each(CASES.map((c) => [c.label, c] as const))('%s: heart and field borders ≥ 3:1', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    const surfaces = { ...s, lowest: resolveColor(c.themeId, '--surface-lowest', s.bg, c.overrides) }
    for (const token of ['--heart', '--border-field']) {
      for (const [name, bg] of Object.entries(surfaces)) {
        const color = resolveColor(c.themeId, token, bg, c.overrides)
        expect(contrastRatio(color, bg), `${token} over ${name}`).toBeGreaterThanOrEqual(LARGE_TEXT_OR_CONTROL)
      }
    }
  })

  // A theme that leaves these to the Chameleon block follows the playing cover.
  it.each(THEMES.filter((t) => t.id !== 'camaleon').map((t) => t.id))('%s declares its own heart, glow and status colors', (id) => {
    const vars = themeVars(id)
    for (const token of ['--heart', '--glow', '--aura', '--ok', '--warn', '--error', '--info', '--border-field']) {
      expect(`${token}: ${vars.get(token)}`).not.toContain('--tint-')
    }
    const resolve = (token: string) => resolveColor(id, token, undefined, { '--tint-h': '0' })
    expect(resolve('--heart')).toEqual(resolveColor(id, '--heart', undefined, { '--tint-h': '180' }))
  })
})

describe('form fields take the 3:1 outline (forms.css)', () => {
  it('every input, select and textarea draws --border with --border-field', () => {
    const forms = readFileSync(resolve(__dirname, '../../styles/forms.css'), 'utf8')
    expect(forms).toMatch(/textarea\s*\{[^}]*--border:\s*var\(--border-field\)/)
  })
})

// #893: every screen themes via `[data-theme]` semantic tokens; neither
// `@custom-variant dark` nor the removed legacy color aliases may return.
const REMOVED_LEGACY_ALIASES = [
  '--color-primary',
  '--color-primary-hover',
  '--color-background-light',
  '--color-background-dark',
  '--color-surface-dark',
  '--color-surface-light',
  '--color-surface-highlight',
  '--color-border-dark',
  '--color-sidebar',
  '--color-text-secondary',
  '--color-success',
  '--color-warning',
  '--color-purple',
]

describe('no dark: variant or legacy color aliases in main.css (#893)', () => {
  const css = readFileSync(resolve(__dirname, '../../styles/main.css'), 'utf8')

  it('main.css no longer declares @custom-variant dark', () => {
    expect(css).not.toMatch(/@custom-variant\s+dark\b/)
  })

  it.each(REMOVED_LEGACY_ALIASES)('main.css no longer declares %s', (alias) => {
    expect(css).not.toMatch(new RegExp(`${alias}\\s*:`))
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

describe('global keyboard focus ring and scroll-padding-bottom (main.css)', () => {
  const css = readFileSync(resolve(__dirname, '../../styles/main.css'), 'utf8')
  const baseLayerMatch = css.match(/@layer\s+base\s*\{([\s\S]*?)\n\}/)

  it('defines a global :focus-visible rule inside @layer base with two-color outline and shadow', () => {
    expect(baseLayerMatch).not.toBeNull()
    const baseLayer = baseLayerMatch![1]
    const focusRule = baseLayer.match(/:focus-visible\s*\{([^}]*)\}/)
    expect(focusRule).not.toBeNull()
    expect(focusRule![1]).toMatch(/outline:\s*2px\s+solid\s+var\(--accent\)/)
    expect(focusRule![1]).toMatch(/outline-offset:\s*2px/)
    expect(focusRule![1]).toMatch(/box-shadow:\s*0\s+0\s+0\s+4px\s+var\(--bg-base\)/)
  })

  it('sets scroll-padding-bottom on #page-content view scroll containers to clear StatusBar', () => {
    expect(baseLayerMatch).not.toBeNull()
    const baseLayer = baseLayerMatch![1]
    expect(baseLayer).toMatch(/#page-content[\s\S]*?scroll-padding-bottom:\s*calc\(var\(--status-bar-h,\s*48px\)\s*\+\s*12px\)/)
  })
})

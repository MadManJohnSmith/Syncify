// (b) WCAG AA contrast of every theme, measured on the tokens of the REAL
// styles/main.css: if someone changes a color and it falls below the threshold,
// this fails (fix the theme, not the test).
//   · normal text: ≥ 4.5:1 · large text and controls: ≥ 3:1
import { describe, it, expect } from 'vitest'
import { readFileSync, readdirSync } from 'node:fs'
import { relative, resolve } from 'node:path'
import { compositeOver, contrastRatio, parseColor, type Rgb } from '@/utils/colorContrast'
import { THEMES } from '@/composables/useTheme'
import { resolveColor, resolveSurfaces, themeVars } from '../helpers/themeTokens'

const SRC_ROOT = resolve(__dirname, '../..')
const TOKENS_CSS = readFileSync(resolve(SRC_ROOT, 'styles/tokens.css'), 'utf8')
const BUTTONS_CSS = readFileSync(resolve(SRC_ROOT, 'styles/buttons.css'), 'utf8')

function walkVueFiles(dir: string): string[] {
  const out: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name)
    if (entry.isDirectory()) out.push(...walkVueFiles(full))
    else if (entry.name.endsWith('.vue')) out.push(full)
  }
  return out.sort()
}

function extractOpenTags(template: string, tagNames: readonly string[]): string[] {
  const tags: string[] = []
  const re = new RegExp(`<(${tagNames.join('|')})(?=[\\s/>])`, 'g')
  let match: RegExpExecArray | null
  while ((match = re.exec(template))) {
    const start = match.index
    let i = start + match[0].length
    let quote: string | null = null
    while (i < template.length) {
      const ch = template[i]
      if (quote) {
        if (ch === quote) quote = null
      } else if (ch === '"' || ch === "'") {
        quote = ch
      } else if (ch === '>') {
        tags.push(template.slice(start, i + 1))
        break
      }
      i++
    }
  }
  return tags
}

function parseRootToken(css: string, token: string): string {
  const m = css.match(new RegExp(`${token}\\s*:\\s*([^;]+);`))
  if (!m) throw new Error(`tokens.css does not declare ${token}`)
  return m[1].trim()
}

function parseCssRuleProp(css: string, selectorRe: RegExp, prop: string): string | null {
  const rule = css.match(selectorRe)
  if (!rule) return null
  const m = rule[1].match(new RegExp(`(?:^|[;\\s])${prop}\\s*:\\s*([^;]+);`))
  return m ? m[1].trim() : null
}

function resolveCssColorExpr(
  expr: string,
  themeId: string,
  bg: Rgb,
  overrides: Record<string, string>,
): Rgb {
  const mix = expr.match(/^color-mix\(\s*in\s+srgb\s*,\s*var\(\s*(--[\w-]+)\s*\)\s+([\d.]+)%\s*,\s*transparent\s*\)$/)
  if (mix) {
    const base = resolveColor(themeId, mix[1], bg, overrides)
    return compositeOver({ ...base, a: Number(mix[2]) / 100 }, bg)
  }
  const varRef = expr.match(/^var\(\s*(--[\w-]+)\s*\)$/)
  if (varRef) {
    const token = varRef[1]
    if (token === '--danger-solid' || token === '--danger-solid-hover' || token === '--on-danger') {
      const parsed = parseColor(parseRootToken(TOKENS_CSS, token))
      if (!parsed) throw new Error(`Cannot parse ${token}`)
      return parsed
    }
    return resolveColor(themeId, token, bg, overrides)
  }
  const parsed = parseColor(expr)
  if (!parsed) throw new Error(`Unsupported CSS color expression: ${expr}`)
  return parsed
}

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

  // WCAG 1.4.11: the favorite heart and interactive control/field boundaries require ≥ 3:1.
  it.each(CASES.map((c) => [c.label, c] as const))('%s: heart, field and control borders ≥ 3:1', (_label, c) => {
    const s = resolveSurfaces(c.themeId, c.overrides)
    const surfaces = { ...s, lowest: resolveColor(c.themeId, '--surface-lowest', s.bg, c.overrides) }
    for (const token of ['--heart', '--border-field', '--border-control']) {
      for (const [name, bg] of Object.entries(surfaces)) {
        const color = resolveColor(c.themeId, token, bg, c.overrides)
        expect(contrastRatio(color, bg), `${token} over ${name}`).toBeGreaterThanOrEqual(LARGE_TEXT_OR_CONTROL)
      }
    }
  })

  // A theme that leaves these to the Chameleon block follows the playing cover.
  it.each(THEMES.filter((t) => t.id !== 'camaleon').map((t) => t.id))('%s declares its own heart, glow and status colors', (id) => {
    const vars = themeVars(id)
    for (const token of ['--heart', '--glow', '--aura', '--ok', '--warn', '--error', '--info', '--border-field', '--border-control']) {
      expect(`${token}: ${vars.get(token)}`).not.toContain('--tint-')
    }
    const resolve = (token: string) => resolveColor(id, token, undefined, { '--tint-h': '0' })
    expect(resolve('--heart')).toEqual(resolveColor(id, '--heart', undefined, { '--tint-h': '180' }))
  })
})

describe('semantic state tokens: --focus-outline, --focus-ring, and .btn--danger (WCAG 2.2 SC 1.4.3 & SC 1.4.11)', () => {
  const focusOutlineRaw = parseRootToken(TOKENS_CSS, '--focus-outline')
  const focusRingRaw = parseRootToken(TOKENS_CSS, '--focus-ring')
  const dangerBgExpr = parseCssRuleProp(BUTTONS_CSS, /\.btn--danger\s*\{([^}]*)\}/, 'background')
  const dangerColorExpr = parseCssRuleProp(BUTTONS_CSS, /\.btn--danger\s*\{([^}]*)\}/, 'color')
  const dangerHoverBgExpr = parseCssRuleProp(BUTTONS_CSS, /\.btn--danger:hover:not\(:disabled\)\s*\{([^}]*)\}/, 'background')
  const dangerHoverColorExpr = parseCssRuleProp(BUTTONS_CSS, /\.btn--danger:hover:not\(:disabled\)\s*\{([^}]*)\}/, 'color')

  it('--focus-outline and --focus-ring in tokens.css use opaque var(--accent) without translucent color-mix', () => {
    expect(focusOutlineRaw).toMatch(/2px\s+solid\s+var\(--accent\)/)
    expect(focusOutlineRaw).not.toContain('color-mix(')
    expect(focusRingRaw).not.toContain('color-mix(')
  })

  it.each(CASES.map((c) => [c.label, c] as const))('%s: --focus-outline accent achieves ≥ 3:1 over all surfaces', (_label, c) => {
    const outerMatch = focusOutlineRaw.match(/\bsolid\s+(.+)$/)
    expect(outerMatch, '--focus-outline must declare solid accent color').not.toBeNull()
    const outerExpr = outerMatch![1].trim()
    const s = resolveSurfaces(c.themeId, c.overrides)
    for (const [name, bg] of Object.entries(s)) {
      const ring = resolveCssColorExpr(outerExpr, c.themeId, bg, c.overrides)
      expect(contrastRatio(ring, bg), `--focus-outline over ${name}`).toBeGreaterThanOrEqual(LARGE_TEXT_OR_CONTROL)
    }
  })

  it.each(CASES.map((c) => [c.label, c] as const))('%s: .btn--danger normal and hover text ≥ 4.5:1 over all surfaces', (_label, c) => {
    expect(dangerBgExpr).not.toBeNull()
    expect(dangerColorExpr).not.toBeNull()
    expect(dangerHoverBgExpr).not.toBeNull()
    const s = resolveSurfaces(c.themeId, c.overrides)
    for (const [name, bg] of Object.entries(s)) {
      const normalBg = resolveCssColorExpr(dangerBgExpr!, c.themeId, bg, c.overrides)
      const normalFg = resolveCssColorExpr(dangerColorExpr!, c.themeId, normalBg, c.overrides)
      expect(contrastRatio(normalFg, normalBg), `.btn--danger normal over ${name}`).toBeGreaterThanOrEqual(NORMAL_TEXT)

      const hoverBg = resolveCssColorExpr(dangerHoverBgExpr!, c.themeId, bg, c.overrides)
      const hoverFg = resolveCssColorExpr(dangerHoverColorExpr ?? dangerColorExpr!, c.themeId, hoverBg, c.overrides)
      expect(contrastRatio(hoverFg, hoverBg), `.btn--danger:hover over ${name}`).toBeGreaterThanOrEqual(NORMAL_TEXT)
    }
  })

  it('no .vue file under ui/src/ uses translucent focus:ring-accent/<opacity> utilities', () => {
    const offenders: string[] = []
    for (const file of walkVueFiles(SRC_ROOT)) {
      const src = readFileSync(file, 'utf8')
      const matches = src.match(/(?:focus|focus-visible):ring-accent\/[^\s"'`]+/g)
      if (matches) {
        offenders.push(`${relative(SRC_ROOT, file)}: ${matches.join(', ')}`)
      }
    }
    expect(offenders).toEqual([])
  })
})

describe('form fields take the 3:1 outline (forms.css)', () => {
  it('every input, select and textarea draws --border with --border-field', () => {
    const forms = readFileSync(resolve(__dirname, '../../styles/forms.css'), 'utf8')
    expect(forms).toMatch(/textarea\s*\{[^}]*--border:\s*var\(--border-field\)/)
  })
})

describe('interactive control boundaries use --border-control (WCAG 2.2 SC 1.4.11)', () => {
  const mainCss = readFileSync(resolve(__dirname, '../../styles/main.css'), 'utf8')
  const buttonsCss = readFileSync(resolve(__dirname, '../../styles/buttons.css'), 'utf8')
  const filtersCss = readFileSync(resolve(__dirname, '../../styles/filters.css'), 'utf8')

  it('main.css exposes --color-line-control in @theme inline and applies --border-control in @layer base', () => {
    expect(mainCss).toMatch(/@theme\s+inline\s*\{[\s\S]*--color-line-control:\s*var\(--border-control\);/)
    expect(mainCss).toMatch(/input:not\(\[type="range"\]\),\s*select,\s*textarea\s*\{[^}]*border-color:\s*var\(--border-control\);/)
  })

  it('html.render-lite rules do not strip control borders', () => {
    const renderLiteRules = [...mainCss.matchAll(/html\.render-lite[^{]*\{([^}]*)\}/g)].map((m) => m[1]).join('\n')
    expect(renderLiteRules).not.toMatch(/\bborder(?:-color|-width)?\s*:\s*(?:none|0|transparent)/)
  })

  it('buttons.css and filters.css apply --border-control to interactive controls while keeping decorative containers on --border', () => {
    expect(buttonsCss).toMatch(/\.btn--secondary\s*\{[^}]*border-color:\s*var\(--border-control\)/)
    expect(buttonsCss).toMatch(/\.choice-card\s*\{[^}]*border:\s*1px\s+solid\s+var\(--border-control\)/)
    expect(filtersCss).toMatch(/\.filter-pill,\s*\.filter-chip\s*\{[^}]*border:\s*1px\s+solid\s+var\(--border-control\)/)
    expect(filtersCss).toMatch(/\.filter-field\s*\{[^}]*border:\s*1px\s+solid\s+var\(--border-control\)/)
    // Decorative containers stay quiet on --border.
    expect(filtersCss).toMatch(/\.filter-card\s*\{[^}]*border:\s*1px\s+solid\s+var\(--border\)/)
    expect(filtersCss).toMatch(/\.filter-tray\s*\{[^}]*border:\s*1px\s+solid\s+var\(--border\)/)
    expect(filtersCss).toMatch(/\.view-tabs\s*\{[^}]*border:\s*1px\s+solid\s+var\(--border\)/)
  })

  it('target views use border-line-control / btn--secondary for interactive controls and keep decorative dividers on border-line', () => {
    const readView = (rel: string) => readFileSync(resolve(__dirname, '../..', rel), 'utf8')
    const logs = readView('views/LogsView.vue')
    const accounts = readView('views/AccountsView.vue')
    const playlist = readView('views/PlaylistView.vue')
    const metadata = readView('views/MetadataView.vue')
    const migration = readView('components/MigrationTransferPanel.vue')

    // Interactive outline/secondary buttons and transparent controls use --border-control via btn--secondary or border-line-control.
    expect(logs).toContain('btn--secondary')
    expect(logs).toContain('border border-line bg-surface')
    expect(accounts).toContain('border-2 border-dashed border-line-control')
    expect(accounts).toContain('border border-line-control bg-transparent')
    expect(accounts).toContain('border-b border-line')
    expect(playlist).toContain('bg-transparent text-ink border border-line-control')
    expect(playlist).toContain('btn--secondary')
    expect(metadata).toContain('border border-line-control bg-transparent')
    expect(metadata).toContain('border border-line-control rounded-lg')
    expect(metadata).toContain('border-t border-line')
    expect(migration).toContain('data-testid="view-job-details" class="btn btn--secondary"')
    expect(migration).toContain('border-b border-line')

    // No interactive <input>, <select>, <textarea>, or <button> in the five target files should rely on low-contrast border-line.
    for (const [name, src] of [
      ['LogsView.vue', logs],
      ['AccountsView.vue', accounts],
      ['PlaylistView.vue', playlist],
      ['MetadataView.vue', metadata],
      ['MigrationTransferPanel.vue', migration],
    ] as const) {
      const template = src.match(/<template>([\s\S]*)<\/template>/)?.[1] ?? ''
      const offenders = extractOpenTags(template, ['input', 'select', 'textarea', 'button'])
        .filter((tag) => /\bborder-line(?:\/|\s|"|'|$)/.test(tag))
      expect(offenders, `${name} interactive controls should use border-line-control instead of border-line`).toEqual([])
    }
  })

  it('no interactive <button> or <IconButton> across ui/src/ uses low-contrast border-line for control borders', () => {
    const offenders: string[] = []
    for (const file of walkVueFiles(SRC_ROOT)) {
      const src = readFileSync(file, 'utf8')
      const template = src.match(/<template>([\s\S]*)<\/template>/)?.[1] ?? ''
      const buttonTags = extractOpenTags(template, ['button', 'IconButton'])
      for (const tag of buttonTags) {
        // Decorative single-side row/section bottom dividers (e.g. `border-b border-line`)
        // are not control outlines and stay intentionally quiet on --border.
        const isBottomDividerOnly = /\bborder-b\s+border-line\b/.test(tag) && !/\bborder(?:\s|-2|-dashed)\b/.test(tag)
        if (!isBottomDividerOnly && /\bborder-line(?:\/|\s|"|'|$)/.test(tag)) {
          offenders.push(`${relative(SRC_ROOT, file)}: ${tag.replace(/\s+/g, ' ').slice(0, 120)}`)
        }
      }
    }
    expect(offenders).toEqual([])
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

function collectSourceFiles(dir: string): string[] {
  const results: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === '__tests__') continue
    const full = resolve(dir, entry.name)
    if (entry.isDirectory()) {
      results.push(...collectSourceFiles(full))
    } else if (entry.name.endsWith('.css') || entry.name.endsWith('.vue')) {
      results.push(full)
    }
  }
  return results
}

describe('forced-colors support and native focus outline guardrails (WCAG 2.2 SC 2.4.7 & SC 1.4.11)', () => {
  const srcRoot = resolve(__dirname, '../..')
  const mainCss = readFileSync(resolve(srcRoot, 'styles/main.css'), 'utf8')
  const tokensCss = readFileSync(resolve(srcRoot, 'styles/tokens.css'), 'utf8')
  const selectionCss = readFileSync(resolve(srcRoot, 'styles/selection.css'), 'utf8')
  const filtersCss = readFileSync(resolve(srcRoot, 'styles/filters.css'), 'utf8')
  const baseToggleVue = readFileSync(resolve(srcRoot, 'components/settings/BaseToggle.vue'), 'utf8')
  const progressBarVue = readFileSync(resolve(srcRoot, 'components/ui/ProgressBar.vue'), 'utf8')
  const seekBarVue = readFileSync(resolve(srcRoot, 'components/ui/SeekBar.vue'), 'utf8')
  const lyricsWaveformVue = readFileSync(resolve(srcRoot, 'components/lyrics/LyricsWaveformSlider.vue'), 'utf8')
  const appSidebarVue = readFileSync(resolve(srcRoot, 'components/shell/AppSidebar.vue'), 'utf8')
  const downloadsViewVue = readFileSync(resolve(srcRoot, 'views/DownloadsView.vue'), 'utf8')
  const dashboardViewVue = readFileSync(resolve(srcRoot, 'views/DashboardView.vue'), 'utf8')

  it('main.css defines @media (forced-colors: active) with 2px solid Highlight :focus-visible outline, 2px offset, shared tokens, and active route fallback', () => {
    const forcedColorsMatch = mainCss.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'main.css must define @media (forced-colors: active)').not.toBeNull()
    const block = forcedColorsMatch![1]
    const focusRule = block.match(/:focus-visible\s*\{([^}]*)\}/)
    expect(focusRule, '@media (forced-colors: active) must define :focus-visible').not.toBeNull()
    expect(focusRule![1]).toMatch(/outline:\s*2px\s+solid\s+Highlight/)
    expect(focusRule![1]).toMatch(/outline-offset:\s*2px/)
    expect(block).toMatch(/--forced-border:\s*ButtonBorder/)
    expect(block).toMatch(/--forced-accent:\s*Highlight/)
    expect(block).toMatch(/--forced-accent-text:\s*HighlightText/)
    expect(block).toMatch(/\[aria-current="page"\]\s*\{[^}]*border-color:\s*Highlight/)
  })

  it('ProgressBar.vue defines Forced Colors ButtonBorder track and Highlight fill with forced-color-adjust: none', () => {
    const forcedColorsMatch = progressBarVue.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'ProgressBar.vue must define @media (forced-colors: active)').not.toBeNull()
    const block = forcedColorsMatch![1]
    expect(block).toMatch(/\.progress-track\s*\{[^}]*border:\s*1px\s+solid\s+ButtonBorder/)
    expect(block).toMatch(/\.progress-fill[\s\S]*?forced-color-adjust:\s*none/)
    expect(block).toMatch(/\.progress-fill[\s\S]*?background:\s*Highlight/)
  })

  it('DownloadsView.vue and DashboardView.vue use shared ProgressBar instead of ad-hoc role="progressbar" elements', () => {
    expect(downloadsViewVue).toMatch(/<ProgressBar\b/)
    expect(downloadsViewVue).not.toMatch(/role="progressbar"/)
    expect(dashboardViewVue).toMatch(/<ProgressBar\b/)
    expect(dashboardViewVue).not.toMatch(/role="progressbar"/)
  })

  it('SeekBar.vue restores native slider appearance with Highlight accent and keeps thin thumb visible in Forced Colors', () => {
    const forcedColorsMatch = seekBarVue.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'SeekBar.vue must define @media (forced-colors: active)').not.toBeNull()
    const block = forcedColorsMatch![1]
    expect(block).toMatch(/appearance:\s*auto/)
    expect(block).toMatch(/accent-color:\s*Highlight/)
    expect(block).toMatch(/\.seek-bar--thin::-webkit-slider-thumb\s*\{[^}]*transform:\s*scale\(1\)/)
    expect(block).toMatch(/\.seek-bar--thin::-moz-range-thumb\s*\{[^}]*transform:\s*scale\(1\)/)
    expect(seekBarVue).toMatch(/\.seek-bar:focus-visible\s*\{[^}]*outline:\s*var\(--focus-outline\)/)
  })

  it('LyricsWaveformSlider.vue renders ButtonBorder container, CanvasText markers, Highlight playhead and focus outline in Forced Colors', () => {
    const forcedColorsMatch = lyricsWaveformVue.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'LyricsWaveformSlider.vue must define @media (forced-colors: active)').not.toBeNull()
    const block = forcedColorsMatch![1]
    expect(block).toMatch(/\.waveform-display\s*\{[^}]*border:\s*1px\s+solid\s+ButtonBorder/)
    expect(block).toMatch(/\.waveform-display:focus-visible\s*\{[^}]*outline:\s*2px\s+solid\s+Highlight/)
    expect(block).toMatch(/\.waveform-marker\s*\{[^}]*border-inline-start:\s*2px\s+solid\s+CanvasText/)
    expect(block).toMatch(/\.waveform-playhead\s*\{[^}]*border-inline-start:\s*2px\s+solid\s+Highlight/)
  })

  it('filters.css defines Forced Colors rules for active pills/chips, native select arrows, and active view tabs', () => {
    const forcedColorsMatch = filtersCss.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'filters.css must define @media (forced-colors: active)').not.toBeNull()
    const block = forcedColorsMatch![1]
    expect(block).toMatch(/\.filter-pill\.is-on[\s\S]*?forced-color-adjust:\s*none/)
    expect(block).toMatch(/\.filter-pill\.is-on[\s\S]*?background:\s*Highlight/)
    expect(block).toMatch(/\.filter-pill\.is-on[\s\S]*?color:\s*HighlightText/)
    expect(block).toMatch(/select\.filter-field\s*\{[^}]*appearance:\s*auto/)
    expect(block).toMatch(/select\.filter-field\s*\{[^}]*background-image:\s*none/)
    expect(block).toMatch(/\.view-tab\[aria-current="page"\][\s\S]*?border-color:\s*Highlight/)
    expect(block).toMatch(/\.view-tab\[aria-current="page"\]::before[\s\S]*?background:\s*Highlight/)
  })

  it('AppSidebar.vue uses real CSS borders and Forced Colors Highlight border + left bar for active route links', () => {
    expect(appSidebarVue).not.toMatch(/ring-1\s+ring-inset/)
    expect(appSidebarVue).toMatch(/border-transparent/)
    expect(appSidebarVue).toMatch(/border-line-strong/)
    const forcedColorsMatch = appSidebarVue.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'AppSidebar.vue must define @media (forced-colors: active)').not.toBeNull()
    const block = forcedColorsMatch![1]
    expect(block).toMatch(/\.sidebar-nav-link\[aria-current="page"\]\s*\{[^}]*border-color:\s*Highlight/)
    expect(block).toMatch(/\.sidebar-nav-link\[aria-current="page"\]::before\s*\{[\s\S]*?border-inline-start:\s*3px\s+solid\s+Highlight/)
  })

  it('tokens.css @utility focus-ring uses native outline tokens instead of outline: none', () => {
    const utilMatch = tokensCss.match(/@utility\s+focus-ring\s*\{([^}]*)\}/)
    expect(utilMatch).not.toBeNull()
    expect(utilMatch![1]).not.toMatch(/\boutline\s*:\s*(?:none|0\b)/)
    expect(utilMatch![1]).toMatch(/outline:\s*var\(--focus-outline\)/)
    expect(utilMatch![1]).toMatch(/outline-offset:\s*var\(--focus-outline-offset\)/)
  })

  it('selection.css adds a Forced Colors border-inline-start Highlight indicator for .is-now-playing', () => {
    const forcedColorsMatch = selectionCss.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'selection.css must define @media (forced-colors: active)').not.toBeNull()
    expect(forcedColorsMatch![1]).toMatch(/\.is-now-playing(?:::before)?\s*\{[\s\S]*?border-inline-start:\s*3px\s+solid\s+Highlight/)
  })

  it('BaseToggle.vue defines Forced Colors ButtonText and Highlight borders for the switch track and thumb', () => {
    const forcedColorsMatch = baseToggleVue.match(/@media\s*\(forced-colors:\s*active\)\s*\{([\s\S]*?)\n\}/)
    expect(forcedColorsMatch, 'BaseToggle.vue must define @media (forced-colors: active)').not.toBeNull()
    const block = forcedColorsMatch![1]
    expect(block).toMatch(/ButtonText/)
    expect(block).toMatch(/Highlight/)
  })

  it('rejects raw outline: none / outline: 0 and outline-none without a transparent or forced-colors outline fallback across ui/src/', () => {
    const offenders: string[] = []
    for (const file of collectSourceFiles(srcRoot)) {
      const rel = file.slice(srcRoot.length + 1)
      const raw = readFileSync(file, 'utf8')
      const stripped = raw
        .replace(/\/\*[\s\S]*?\*\//g, '')
        .replace(/<!--[\s\S]*?-->/g, '')

      // Check CSS blocks (.css files or <style> sections in .vue files)
      const cssBlocks = file.endsWith('.css')
        ? [stripped]
        : [...stripped.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style>/g)].map((m) => m[1])
      for (const css of cssBlocks) {
        for (const match of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
          const body = match[2]
          if (/\boutline\s*:\s*(?:none|0(?:\s|;|!|$))/i.test(body)) {
            const hasFallback = /\boutline(?:-color)?\s*:\s*[^;]*transparent/i.test(body)
            if (!hasFallback) {
              offenders.push(`${rel} [css]: ${match[1].trim()}`)
            }
          }
        }
      }

      // Check Vue templates for outline-none / focus:outline-none / focus-visible:outline-none
      if (file.endsWith('.vue')) {
        const template = stripped.match(/<template>([\s\S]*)<\/template>/)?.[1] ?? ''
        for (const match of template.matchAll(/:?class="([^"]*)"/g)) {
          const cls = match[1]
          if (/\b(?:[\w-]+:)*outline-none\b/.test(cls)) {
            const hasFallback = /\b(?:[\w-]+:)*outline-transparent\b|\bforced-colors:outline\b/.test(cls)
            if (!hasFallback) {
              offenders.push(`${rel} [template]: ${cls.trim().slice(0, 80)}`)
            }
          }
        }
      }
    }
    expect(offenders).toEqual([])
  })
})

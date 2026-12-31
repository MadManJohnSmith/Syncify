// Keeps the code's design tokens (styles/tokens.css and the Tinta block of
// styles/main.css) on the scales of the design system (Syncify Default · Tinta).
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { themeVars } from '../helpers/themeTokens'
import { THEME_PALETTES } from '@/utils/dynamicAccent'
// @ts-expect-error registro local en JS plano, sin declaraciones de tipos
import { CURRENT_SCREENS, LEGACY_VIEWS, MAX_LEGACY_VIEWS } from '../../../eslint-local/screen-registry.js'

const SRC = resolve(__dirname, '../..')
const TOKENS = readFileSync(join(SRC, 'styles/tokens.css'), 'utf8')
const MAIN = readFileSync(join(SRC, 'styles/main.css'), 'utf8')

const SPACING_STEPS = [4, 8, 10, 12, 14, 16, 20, 24, 32]
const RADIUS_STEPS = [4, 8, 12]

function block(css: string, selector: RegExp): string {
  const m = css.match(new RegExp(`${selector.source}\\s*\\{([^}]*)\\}`))
  if (!m) throw new Error(`no block for ${selector}`)
  return m[1]
}

function decls(body: string): Map<string, string> {
  const out = new Map<string, string>()
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out.set(m[1], m[2].trim())
  return out
}

const rootTokens = decls(block(TOKENS, /:root/))
const compactTokens = decls(block(TOKENS, /\.density-compact,\s*\[data-density="compact"\]/))
const themeTokens = decls(block(TOKENS, /@theme/))

/** px values a clamp()/length uses at its ends (the vw middle is free). */
function ends(value: string): number[] {
  const clamp = value.match(/^clamp\(\s*([\d.]+)px\s*,[^,]+,\s*([\d.]+)px\s*\)$/)
  if (clamp) return [Number(clamp[1]), Number(clamp[2])]
  const px = value.match(/^([\d.]+)px$/)
  if (px) return [Number(px[1])]
  throw new Error(`unexpected value ${value}`)
}

describe('design tokens: scales', () => {
  it('spacing tokens are the 4px steps', () => {
    for (const [name, value] of rootTokens) {
      if (name.startsWith('--space-')) expect(SPACING_STEPS, name).toContain(ends(value)[0])
    }
  })

  it('density clamps start and end on spacing steps, in both densities', () => {
    const spacing = ['--density-margin', '--density-gutter', '--density-panel-pad', '--density-card-pad', '--density-nav-pad-y', '--density-nav-pad-x']
    for (const tokens of [rootTokens, compactTokens]) {
      for (const name of spacing) {
        const value = tokens.get(name)
        expect(value, name).toBeDefined()
        for (const end of ends(value!)) expect(SPACING_STEPS, `${name}: ${value}`).toContain(end)
      }
    }
  })

  it('rows never get shorter than the minimum target', () => {
    const min = ends(rootTokens.get('--target-min')!)[0]
    for (const tokens of [rootTokens, compactTokens]) {
      expect(Math.min(...ends(tokens.get('--density-row-height')!))).toBeGreaterThanOrEqual(min)
    }
    expect(min).toBe(32)
    expect(ends(rootTokens.get('--target-touch')!)[0]).toBe(44)
  })

  it('every radius token lands on 4, 8 or 12px', () => {
    const radii = [...themeTokens].filter(([name]) => name.startsWith('--radius'))
    expect(radii.length).toBeGreaterThan(5)
    for (const [name, value] of radii) expect(RADIUS_STEPS, name).toContain(ends(value)[0])
  })

  it('main.css no longer overrides the radius scale', () => {
    expect(MAIN).not.toMatch(/--radius[\w-]*\s*:/)
  })

  it('body-sm, which carries clickable labels, is 0.75rem (12px at 16px base) with a unitless line-height', () => {
    expect(themeTokens.get('--text-body-sm')).toBe('0.75rem')
    expect(Number(themeTokens.get('--text-body-sm--line-height'))).toBeCloseTo(16 / 12, 3)
    expect(themeTokens.get('--text-label-md')).toBe('0.6875rem')
    expect(Number(themeTokens.get('--text-label-md--line-height'))).toBeCloseTo(16 / 11, 3)
    expect(Number(themeTokens.get('--text-body-md--line-height'))).toBeCloseTo(20 / 14, 3)
  })

  it('icon sizes follow the guide (14 · 16 · 18 · 20 · 28)', () => {
    const sizes = ['xs', 'sm', 'md', 'lg', 'xl'].map((k) => ends(rootTokens.get(`--icon-size-${k}`)!)[0])
    expect(sizes).toEqual([14, 16, 18, 20, 28])
    expect(rootTokens.get('--icon-weight-default')).toBe('300')
  })

  it('fluid type uses rem-based clamps (WCAG F94) and lands on the design sizes in a 1440px window at 16px base (24 · 18 · 14 · 14)', () => {
    const at1440 = (value: string, rootPx = 16): number => {
      const m = value.match(/^clamp\(\s*([\d.]+)rem\s*,\s*([\d.]+)rem\s*\+\s*([\d.]+)vw\s*,\s*([\d.]+)rem\s*\)$/)
      if (!m) throw new Error(`not a rem + vw clamp: ${value}`)
      const minPx = Number(m[1]) * rootPx
      const prefPx = Number(m[2]) * rootPx + (Number(m[3]) * 1440) / 100
      const maxPx = Number(m[4]) * rootPx
      return Math.min(Math.max(prefPx, minPx), maxPx)
    }
    const sizes = [
      rootTokens.get('--type-headline')!,
      rootTokens.get('--type-title-lg')!,
      rootTokens.get('--type-title-md')!,
      themeTokens.get('--text-body-md')!,
    ].map((v) => Math.round(at1440(v)))
    expect(sizes).toEqual([24, 18, 14, 14])
    expect(Math.round(at1440(rootTokens.get('--type-label-sm')!))).toBe(10)
    // Compact fluid clamps also use rem + vw and resolve to compact design sizes at 16px base.
    expect([
      compactTokens.get('--type-headline')!,
      compactTokens.get('--type-title-lg')!,
      compactTokens.get('--type-title-md')!,
    ].map((v) => Math.round(at1440(v)))).toEqual([19, 14, 12])
  })

  it('label-sm holds at 0.625rem (10px at 16px base) in Compact', () => {
    expect(compactTokens.get('--type-label-sm')).toBe('0.625rem')
  })

  it('motion has the full token list', () => {
    const motion = ['press', 'fast', 'drawer', 'density', 'standard', 'stage', 'fade', 'panel', 'progress', 'accent'].map(
      (k) => rootTokens.get(`--motion-${k}`),
    )
    expect(motion).toEqual(['80ms', '150ms', '180ms', '280ms', '220ms', '240ms', '300ms', '320ms', '500ms', '600ms'])
  })

  it('shared-element flights and the lyrics peek have their own tokens, off or short with reduced motion', () => {
    expect(rootTokens.get('--motion-shared')).toBe('420ms')
    expect(rootTokens.get('--motion-peek')).toBe('280ms')
    const reduced = decls(block(TOKENS, /:root\[data-reduce-motion="on"\]/))
    expect(reduced.get('--motion-shared')).toBe('0ms')
    expect(reduced.get('--motion-peek')).toBe('150ms')
    expect(reduced.get('--view-rise')).toBe('0px')
  })

  it('reduce motion makes movement instant and caps fades at 150ms', () => {
    const reduced = decls(block(TOKENS, /:root\[data-reduce-motion="on"\]/))
    for (const [name, value] of reduced) {
      if (name.startsWith('--motion-')) expect(['0ms', '150ms'], name).toContain(value)
    }
    expect(reduced.get('--press-scale')).toBe('1')
    expect(TOKENS).toMatch(/@media \(prefers-reduced-motion: reduce\)\s*\{\s*:root:not\(\[data-reduce-motion="off"\]\)/)
  })

  it('status bar popovers are 296px wide', () => {
    expect(rootTokens.get('--popover-w')).toBe('296px')
  })

  it('main.css loads the tokens', () => {
    expect(MAIN).toMatch(/@import\s+['"]\.\/tokens\.css['"]/)
  })

  it('main.css defines @media (prefers-reduced-motion: reduce) covering all 10 infinite animation classes and durations', () => {
    const mediaMatch = MAIN.match(/@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{([\s\S]*?)\n\}/)
    expect(mediaMatch, 'main.css must define @media (prefers-reduced-motion: reduce)').toBeTruthy()
    const body = mediaMatch![1]
    const infiniteClasses = [
      '.animate-pulse',
      '.animate-spin',
      '.animate-bounce',
      '.animate-ping',
      '.animate-spin-slow',
      '.animate-shine',
      '.animate-shimmer',
      '.animate-loading-bar',
      '.progress-shine',
      '.logo-container',
    ]
    for (const cls of infiniteClasses) {
      expect(body, `missing ${cls} in prefers-reduced-motion`).toContain(cls)
    }
    expect(body).toMatch(/animation:\s*none\s*!important/)
    expect(body).toMatch(/animation-duration:\s*0\.01ms\s*!important/)
    expect(body).toMatch(/transition-duration:\s*0\.01ms\s*!important/)
  })

  it('centralizes modal, drawer, toast, and workspace-split tokens', () => {
    const required = [
      '--modal-backdrop',
      '--modal-w-sm',
      '--modal-w-md',
      '--modal-w-lg',
      '--modal-w-xl',
      '--modal-pad',
      '--modal-radius',
      '--drawer-w',
      '--toast-w',
      '--split-rail-w',
      '--split-inspector-w',
    ]
    for (const token of required) {
      expect(rootTokens.get(token), token).toBeDefined()
    }
  })
})

describe('design tokens: Tinta colors match the design system', () => {
  const tinta = themeVars('tinta')
  const expected: Record<string, string> = {
    '--bg-base': '#111113',
    '--bg-shell': '#17171a',
    '--surface-lowest': '#0c0c0e',
    '--surface-1': '#1d1d21',
    '--surface-2': '#26262b',
    '--surface-highest': '#303036',
    '--border': '#2c2c33',
    '--border-hover': '#6e6e78',
    '--text-1': '#f2f2f5',
    '--text-2': '#b5b5be',
    '--text-3': '#9999a3',
    '--accent': '#9cb0cc',
    '--ok': '#12bc84',
    '--error': '#ffb4ab',
  }
  for (const [token, value] of Object.entries(expected)) {
    it(`${token} = ${value}`, () => expect(tinta.get(token)?.toLowerCase()).toBe(value))
  }

  it('the dynamic-accent mirror uses the same surfaces and ink', () => {
    expect(THEME_PALETTES.tinta.surfaces(0).slice(0, 3)).toEqual([tinta.get('--bg-base'), tinta.get('--surface-1'), tinta.get('--surface-2')])
    expect(THEME_PALETTES.tinta.surfaces(0).slice(3)).toEqual([tinta.get('--bg-shell'), tinta.get('--surface-highest')])
    expect(THEME_PALETTES.tinta.onAccent).toBe(tinta.get('--on-accent'))
  })
})

function resolvePattern(pattern: string): string[] {
  const clean = pattern.replace(/^src\//, '')
  if (clean.endsWith('/**/*.vue')) {
    return vueFiles(clean.slice(0, -'/**/*.vue'.length))
  }
  return vueFiles(clean)
}

function vueFiles(path: string): string[] {
  const full = join(SRC, path)
  if (statSync(full).isFile()) return [full]
  return readdirSync(full).flatMap((f) => vueFiles(join(path, f))).filter((f) => f.endsWith('.vue'))
}

describe('redesigned screens', () => {
  it('have no hex or rgb colors in their templates', () => {
    for (const file of (CURRENT_SCREENS as string[]).flatMap(resolvePattern)) {
      const template = (readFileSync(file, 'utf8').match(/<template>([\s\S]*)<\/template>/)?.[1] ?? '').replace(/<!--[\s\S]*?-->/g, '')
      expect(template.match(/#[0-9a-fA-F]{3,8}\b|rgba?\(/g), file).toBeNull()
    }
  })

  it('tracks every view under src/views/ in either CURRENT_SCREENS or LEGACY_VIEWS', () => {
    const currentSet = new Set(
      (CURRENT_SCREENS as string[])
        .flatMap(resolvePattern)
        .map((file) => `src/${relative(SRC, file).replace(/\\/g, '/')}`),
    )
    const legacySet = new Set(LEGACY_VIEWS as string[])

    expect(legacySet.size).toBe((LEGACY_VIEWS as string[]).length)
    for (const file of vueFiles('views').map((f) => `src/${relative(SRC, f).replace(/\\/g, '/')}`).sort()) {
      const inCurrent = currentSet.has(file)
      const inLegacy = legacySet.has(file)
      expect(inCurrent !== inLegacy, `${file}: current=${inCurrent}, legacy=${inLegacy}`).toBe(true)
    }
  })

  it('keeps the legacy views quarantine ratchet tight', () => {
    expect((LEGACY_VIEWS as string[]).length).toBeLessThanOrEqual(MAX_LEGACY_VIEWS)
    expect((LEGACY_VIEWS as string[]).length).toBe(MAX_LEGACY_VIEWS)
  })

  it('covers every component under src/components/ with CURRENT_SCREENS', () => {
    const currentSet = new Set(
      (CURRENT_SCREENS as string[])
        .flatMap(resolvePattern)
        .map((file) => `src/${relative(SRC, file).replace(/\\/g, '/')}`),
    )
    for (const file of vueFiles('components').map((f) => `src/${relative(SRC, f).replace(/\\/g, '/')}`)) {
      expect(currentSet.has(file), `${file} is not covered by CURRENT_SCREENS`).toBe(true)
    }
  })
})

describe('shared transitions and scrollbars', () => {
  const TRANSITIONS = readFileSync(join(SRC, 'styles/transitions.css'), 'utf8')

  it('main.css imports transitions.css with token-driven fade, expand, and custom-scrollbar rules', () => {
    expect(MAIN).toMatch(/@import\s+['"]\.\/transitions\.css['"]/)
    expect(TRANSITIONS).toMatch(/\.fade-enter-active[\s\S]*var\(--motion-fast\)[\s\S]*var\(--motion-ease\)/)
    expect(TRANSITIONS).toMatch(/\.expand-enter-active[\s\S]*var\(--motion-fade\)[\s\S]*var\(--motion-ease\)/)
    expect(TRANSITIONS).toMatch(/\.expand-enter-to[\s\S]*var\(--expand-max-height,\s*600px\)/)
    expect(TRANSITIONS).toMatch(/\.custom-scrollbar::-webkit-scrollbar-track\s*\{[^}]*background:\s*transparent/)
    expect(TRANSITIONS).toMatch(/\.custom-scrollbar::-webkit-scrollbar-thumb\s*\{[^}]*background:\s*var\(--surface-2\)/)
    expect(TRANSITIONS).toMatch(/\.custom-scrollbar::-webkit-scrollbar-thumb:hover\s*\{[^}]*background:\s*var\(--accent\)/)
  })

  it('no Vue SFC redefines .fade-enter-active, .expand-enter-active, or .custom-scrollbar::-webkit-scrollbar in <style scoped>', () => {
    const forbidden: Array<{ label: string; pattern: RegExp }> = [
      { label: '.fade-enter-active', pattern: /\.fade-enter-active\b/ },
      { label: '.expand-enter-active', pattern: /\.expand-enter-active\b/ },
      { label: '.custom-scrollbar::-webkit-scrollbar', pattern: /\.custom-scrollbar::-webkit-scrollbar\b/ },
    ]
    const violations: string[] = []

    for (const file of vueFiles('.')) {
      const content = readFileSync(file, 'utf8')
      const rel = relative(SRC, file).replace(/\\/g, '/')
      for (const match of content.matchAll(/<style\b[^>]*\bscoped\b[^>]*>([\s\S]*?)<\/style>/gi)) {
        const css = match[1].replace(/\/\*[\s\S]*?\*\//g, '')
        for (const { label, pattern } of forbidden) {
          if (pattern.test(css)) {
            violations.push(`${rel}: scoped redefinition of ${label}`)
          }
        }
      }
    }

    expect(violations).toEqual([])
  })

  it('App.vue does not carry standalone .fade-enter-active rules', () => {
    const appVue = readFileSync(join(SRC, 'App.vue'), 'utf8')
    const styles = [...appVue.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style>/gi)]
      .map((m) => m[1].replace(/\/\*[\s\S]*?\*\//g, ''))
      .join('\n')
    expect(styles).not.toMatch(/\.fade-enter-active\b/)
  })
})


// (c) Dynamic accent with extreme covers: the adjusted accent keeps ≥ 3:1 against
// the theme's background/surfaces and the text on it ≥ 4.5:1. The surfaces are
// measured on the real main.css, not on the module's own table.
import { describe, it, expect } from 'vitest'
import { THEMES } from '@/composables/useTheme'
import { contrastRatio, oklchToRgbFitted, parseColor, rgbToOklch, type Rgb } from '@/utils/colorContrast'
import { applyDynamicAccent, computeDynamicAccent, THEME_PALETTES } from '@/utils/dynamicAccent'
import { resolveColor, resolveSurfaces } from '../helpers/themeTokens'

const COVERS: Record<string, Rgb> = {
  'pure white': { r: 255, g: 255, b: 255 },
  'pure black': { r: 0, g: 0, b: 0 },
  'saturated yellow': { r: 255, g: 230, b: 0 },
  'mid gray': { r: 128, g: 128, b: 128 },
  'pure blue': { r: 0, g: 0, b: 255 },
  'dark navy': { r: 10, g: 15, b: 60 },
  'pastel pink': { r: 255, g: 200, b: 220 },
  'saturated red': { r: 230, g: 20, b: 40 },
  'saturated green': { r: 0, g: 200, b: 60 },
  'slightly tinted gray': { r: 120, g: 130, b: 150 },
}

const THEME_IDS = THEMES.map((t) => t.id as string)

describe('computeDynamicAccent', () => {
  it('has a palette for every theme', () => {
    expect(Object.keys(THEME_PALETTES).sort()).toEqual([...THEME_IDS].sort())
  })

  it.each(THEME_IDS)('%s: the palette table matches the tokens of main.css', (id) => {
    const css = resolveSurfaces(id, { '--tint-h': '340', '--tint-k': '1' })
    const table = THEME_PALETTES[id].surfaces(340).map((c) => parseColor(c)!)
    const bgRgb = table[0]
    const fromCss = [css.bg, css.surface1, css.surface2, css.shell, css.highest]
    expect(table).toHaveLength(fromCss.length)
    table.forEach((t, i) => {
      // Table translucent layers are compared against the same background.
      const a = t.a ?? 1
      const opaque = a < 1 ? { r: t.r * a + bgRgb.r * (1 - a), g: t.g * a + bgRgb.g * (1 - a), b: t.b * a + bgRgb.b * (1 - a) } : t
      for (const ch of ['r', 'g', 'b'] as const) expect(Math.abs(opaque[ch] - fromCss[i][ch])).toBeLessThanOrEqual(1.5)
    })
    const onAccent = resolveColor(id, '--on-accent', css.bg, { '--tint-h': '340' })
    if (id !== 'camaleon') {
      const pal = parseColor(THEME_PALETTES[id].onAccent)!
      for (const ch of ['r', 'g', 'b'] as const) expect(Math.abs(pal[ch] - onAccent[ch])).toBeLessThanOrEqual(1.5)
    }
  })

  describe.each(THEME_IDS)('%s', (id) => {
    describe.each(Object.entries(COVERS))('cover: %s', (_name, cover) => {
      it('keeps ≥ 3:1 against the background and ≥ 4.5:1 for the text on the accent (or does not tint)', () => {
        const result = computeDynamicAccent(id, cover)
        const chroma = rgbToOklch(cover).c
        if (chroma < 0.03) {
          expect(result, 'a cover without color leaves the theme accent').toBeNull()
          return
        }
        expect(result).not.toBeNull()
        const hue = rgbToOklch(cover).h
        // Chameleon moves its surfaces with the hue and the intensity: check the extremes.
        const variants = id === 'camaleon' ? [0, 0.5, 1] : [1]
        for (const k of variants) {
          const s = resolveSurfaces(id, { '--tint-h': String(hue), '--tint-k': String(k) })
          const accent = parseColor(result!.accent)!
          const hover = parseColor(result!.accentHover)!
          const onAccent = parseColor(result!.onAccent)!
          for (const [name, bg] of Object.entries(s)) {
            expect(contrastRatio(accent, bg), `accent over ${name} (k=${k})`).toBeGreaterThanOrEqual(3)
            expect(contrastRatio(hover, bg), `hover over ${name} (k=${k})`).toBeGreaterThanOrEqual(3)
          }
          expect(contrastRatio(onAccent, accent), 'text on accent').toBeGreaterThanOrEqual(4.5)
          expect(contrastRatio(onAccent, hover), 'text on hover').toBeGreaterThanOrEqual(4.5)
        }
      })
    })
  })

  it('sweeps all hues and lightnesses without leaving the thresholds', () => {
    const failures: string[] = []
    for (const id of THEME_IDS) {
      for (let h = 0; h < 360; h += 30) {
        for (const [r, g, b] of [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255], [255, 0, 255], [40, 10, 10], [250, 240, 240]]) {
          const rot = rotateHue({ r, g, b }, h)
          const out = computeDynamicAccent(id, rot)
          if (!out) continue
          const s = resolveSurfaces(id, { '--tint-h': String(rgbToOklch(rot).h) })
          const accent = parseColor(out.accent)!
          const ok =
            [s.bg, s.surface1, s.surface2].every((bg) => contrastRatio(accent, bg) >= 3) &&
            contrastRatio(parseColor(out.onAccent)!, accent) >= 4.5
          if (!ok) failures.push(`${id} ${JSON.stringify(rot)}`)
        }
      }
    }
    expect(failures).toEqual([])
  })

  it('preserves the cover hue when it does not have to move far', () => {
    const out = computeDynamicAccent('tinta', { r: 230, g: 20, b: 40 })!
    const hueIn = rgbToOklch({ r: 230, g: 20, b: 40 }).h
    expect(Math.abs(rgbToOklch(parseColor(out.accent)!).h - hueIn)).toBeLessThan(8)
  })

  it('lets the progress bar follow the accent only where the theme uses the accent for it', () => {
    const cover = { r: 230, g: 20, b: 40 }
    expect(computeDynamicAccent('consola', cover)!.prog).toBe(computeDynamicAccent('consola', cover)!.accent)
    expect(computeDynamicAccent('riso', cover)!.prog).toBeUndefined()
    expect(computeDynamicAccent('camaleon', cover)!.prog).toBeUndefined()
  })

  it('returns null without cover or for an unknown theme', () => {
    expect(computeDynamicAccent('tinta', null)).toBeNull()
    expect(computeDynamicAccent('inexistente', { r: 255, g: 0, b: 0 })).toBeNull()
  })

  it('applyDynamicAccent writes and clears the CSS variables', () => {
    const el = document.createElement('div')
    applyDynamicAccent(el, computeDynamicAccent('consola', { r: 230, g: 20, b: 40 }))
    expect(el.style.getPropertyValue('--accent')).toMatch(/^#[0-9a-f]{6}$/)
    expect(el.style.getPropertyValue('--prog')).not.toBe('')
    applyDynamicAccent(el, null)
    expect(el.style.getPropertyValue('--accent')).toBe('')
    expect(el.style.getPropertyValue('--on-accent')).toBe('')
  })
})

/** Same lightness/chroma as `rgb`, hue rotated: varied covers without a fixed table. */
function rotateHue(rgb: Rgb, degrees: number): Rgb {
  const { l, c, h } = rgbToOklch(rgb)
  return oklchToRgbFitted(l, c, (h + degrees) % 360)
}


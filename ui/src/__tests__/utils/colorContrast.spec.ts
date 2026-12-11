import { describe, it, expect } from 'vitest'
import {
  compositeOver,
  contrastRatio,
  oklchToRgb,
  parseColor,
  rgbToHex,
  rgbToOklch,
} from '@/utils/colorContrast'

describe('colorContrast', () => {
  it('contrast black/white is 21:1 and identical colors 1:1', () => {
    expect(contrastRatio({ r: 0, g: 0, b: 0 }, { r: 255, g: 255, b: 255 })).toBeCloseTo(21, 5)
    expect(contrastRatio({ r: 90, g: 90, b: 90 }, { r: 90, g: 90, b: 90 })).toBeCloseTo(1, 5)
  })

  it('matches the WCAG reference value for #767676 over white (4.54:1)', () => {
    const ratio = contrastRatio(parseColor('#767676')!, parseColor('#fff')!)
    expect(ratio).toBeGreaterThan(4.5)
    expect(ratio).toBeCloseTo(4.54, 2)
  })

  it('parses hex, rgb()/rgba() and oklch()', () => {
    expect(parseColor('#1ed760')).toEqual({ r: 30, g: 215, b: 96 })
    expect(parseColor('#fff')).toEqual({ r: 255, g: 255, b: 255 })
    expect(parseColor('rgba(255, 255, 255, 0.045)')).toEqual({ r: 255, g: 255, b: 255, a: 0.045 })
    const ok = parseColor('oklch(1 0 0)')!
    expect(Math.round(ok.r)).toBe(255)
    expect(parseColor('oklch(0.5 0.1 200 / 55%)')!.a).toBeCloseTo(0.55, 5)
    expect(parseColor('not-a-color')).toBeNull()
  })

  it('composites a translucent color over its base', () => {
    const out = compositeOver({ r: 255, g: 255, b: 255, a: 0.5 }, { r: 0, g: 0, b: 0 })
    expect(out).toEqual({ r: 127.5, g: 127.5, b: 127.5 })
  })

  it('OKLCH ↔ sRGB roundtrip keeps the color', () => {
    for (const hex of ['#ff0000', '#1ed760', '#2b3ff2', '#ffb224', '#808080']) {
      const rgb = parseColor(hex)!
      expect(rgbToHex(oklchToRgb(rgbToOklch(rgb)))).toBe(hex)
    }
  })
})

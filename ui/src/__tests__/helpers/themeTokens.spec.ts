import { describe, it, expect } from 'vitest'
import { resolveColor, themeVars } from './themeTokens'

describe('themeTokens helper caching and isolation', () => {
  it('returns identical token entries across repeated themeVars() calls', () => {
    const first = themeVars('tinta')
    const second = themeVars('tinta')
    expect(second).toEqual(first)
    expect(second).not.toBe(first)

    const camaleonFirst = themeVars('camaleon')
    const camaleonSecond = themeVars('camaleon')
    expect(camaleonSecond).toEqual(camaleonFirst)
    expect(camaleonSecond).not.toBe(camaleonFirst)
  })

  it('isolates caller mutations to the Map returned by themeVars()', () => {
    const baseline = resolveColor('tinta', '--bg-base')
    const vars = themeVars('tinta')
    const originalBg = vars.get('--bg-base')

    vars.set('--bg-base', '#ff00ff')
    vars.delete('--accent')
    vars.set('--injected-token', '#00ff00')

    const fresh = themeVars('tinta')
    expect(fresh.get('--bg-base')).toBe(originalBg)
    expect(fresh.get('--accent')).toBeDefined()
    expect(fresh.has('--injected-token')).toBe(false)
    expect(resolveColor('tinta', '--bg-base')).toEqual(baseline)
  })

  it('isolates resolveColor() overrides across calls without mutating cached vars', () => {
    const defaultCamaleonBg = resolveColor('camaleon', '--bg-base')
    const tintBefore = themeVars('camaleon').get('--tint-h')

    const redBg = resolveColor('camaleon', '--bg-base', undefined, { '--tint-h': '20', '--tint-k': '1' })
    const blueBg = resolveColor('camaleon', '--bg-base', undefined, { '--tint-h': '240', '--tint-k': '1' })
    expect(redBg).not.toEqual(blueBg)

    // Subsequent lookup without overrides must match the original baseline.
    expect(resolveColor('camaleon', '--bg-base')).toEqual(defaultCamaleonBg)
    expect(themeVars('camaleon').get('--tint-h')).toBe(tintBefore)

    // Direct token override applies only to that invocation.
    const tintaBaseline = resolveColor('tinta', '--bg-base')
    const overridden = resolveColor('tinta', '--bg-base', undefined, { '--bg-base': '#ffffff' })
    expect(overridden).toEqual({ r: 255, g: 255, b: 255 })
    expect(resolveColor('tinta', '--bg-base')).toEqual(tintaBaseline)
  })

  it('throws the exact error for unknown theme IDs on repeated calls', () => {
    const expected = 'main.css has no [data-theme="nonexistent-theme"] block'
    expect(() => themeVars('nonexistent-theme')).toThrowError(expected)
    expect(() => themeVars('nonexistent-theme')).toThrowError(expected)
    expect(() => resolveColor('nonexistent-theme', '--bg-base')).toThrowError(expected)
  })
})

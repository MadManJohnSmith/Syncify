// (a) With the "dynamic cover color" toggle on, the accent variables are applied
// in every theme (the 4 default ones and the service ones); off, they are removed.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { THEMES, useTheme, type ThemeId } from '@/composables/useTheme'
import { coverColor, setCoverColor, startDynamicAccent } from '@/composables/useDynamicAccent'
import { computeDynamicAccent } from '@/utils/dynamicAccent'
import { resetMocks } from '../setup'

const VARS = ['--accent', '--accent-hover', '--accent-soft', '--on-accent'] as const
const COVER = { r: 230, g: 20, b: 40 }

function inline(name: string) {
  return document.documentElement.style.getPropertyValue(name)
}

describe('useDynamicAccent (#791)', () => {
  let stop: () => void

  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    const { setDynamicCover, setTheme } = useTheme()
    setDynamicCover(false)
    setTheme('tinta')
    setCoverColor(null)
    stop = startDynamicAccent()
  })

  afterEach(() => {
    stop()
    setCoverColor(null)
  })

  it.each(THEMES.map((t) => [t.id, t.id] as const))('%s: toggle on applies the accent of the cover; off removes it', (_label, id) => {
    const { setTheme, setDynamicCover } = useTheme()
    setTheme(id as ThemeId)
    setCoverColor(COVER)

    // Off: the theme keeps its own tokens (no inline override).
    for (const v of VARS) expect(inline(v), `${id} ${v} with toggle off`).toBe('')

    setDynamicCover(true)
    const expected = computeDynamicAccent(id, COVER)!
    expect(inline('--accent')).toBe(expected.accent)
    expect(inline('--accent-hover')).toBe(expected.accentHover)
    expect(inline('--accent-soft')).toBe(expected.accentSoft)
    expect(inline('--on-accent')).toBe(expected.onAccent)
    expect(inline('--accent')).toMatch(/^#[0-9a-f]{6}$/)

    setDynamicCover(false)
    for (const v of VARS) expect(inline(v), `${id} ${v} after turning it off`).toBe('')
  })

  it('follows theme changes and cover changes while the toggle is on', () => {
    const { setTheme, setDynamicCover } = useTheme()
    const yellow = { r: 255, g: 230, b: 0 }
    setDynamicCover(true)
    setCoverColor(yellow)
    const inInk = inline('--accent')
    setTheme('riso')
    expect(inline('--accent')).toBe(computeDynamicAccent('riso', yellow)!.accent)
    expect(inline('--accent')).not.toBe(inInk)
    setCoverColor({ r: 0, g: 200, b: 60 })
    expect(inline('--accent')).toBe(computeDynamicAccent('riso', { r: 0, g: 200, b: 60 })!.accent)
  })

  it('without a cover, or with a cover without color, the theme keeps its accent', () => {
    const { setTheme, setDynamicCover } = useTheme()
    setTheme('consola')
    setDynamicCover(true)
    expect(inline('--accent')).toBe('')
    setCoverColor({ r: 255, g: 255, b: 255 })
    expect(inline('--accent')).toBe('')
    setCoverColor(COVER)
    expect(inline('--accent')).not.toBe('')
    setCoverColor(null)
    expect(inline('--accent')).toBe('')
    expect(coverColor.value).toBeNull()
  })

  it('stopping clears the overrides', () => {
    const { setDynamicCover } = useTheme()
    setDynamicCover(true)
    setCoverColor(COVER)
    expect(inline('--accent')).not.toBe('')
    stop()
    expect(inline('--accent')).toBe('')
    stop = startDynamicAccent()
  })
})

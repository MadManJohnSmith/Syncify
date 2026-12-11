import { describe, it, expect } from 'vitest'
import { trackRowBackground } from '@/utils/trackRowState'

// #794: con Shift, las filas impares perdían el fondo de selección por el rayado.
describe('trackRowBackground', () => {
  const base = { selected: false, odd: false, playing: false, highlighted: false }

  it('tres filas seleccionadas consecutivas llevan el mismo fondo, sea cual sea la paridad', () => {
    const rows = [false, true, false].map((odd) => trackRowBackground({ ...base, selected: true, odd }))
    expect(new Set(rows)).toEqual(new Set(['bg-accent-soft']))
  })

  it('la selección gana al rayado, al sonando y al resaltado puntual', () => {
    expect(trackRowBackground({ selected: true, odd: true, playing: true, highlighted: true })).toBe('bg-accent-soft')
  })

  it('sin selección conserva el rayado y los demás estados', () => {
    expect(trackRowBackground({ ...base, odd: true })).toBe('bg-surface/30')
    expect(trackRowBackground({ ...base, playing: true, odd: true })).toBe('bg-primary/5')
    expect(trackRowBackground({ ...base })).toBe('')
  })
})

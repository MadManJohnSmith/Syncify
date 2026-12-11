import { describe, it, expect, beforeEach } from 'vitest'
import { clearScrollPositionsForTests, getScrollPosition, saveScrollPosition } from '@/utils/scrollMemory'

describe('scrollMemory', () => {
  beforeEach(() => clearScrollPositionsForTests())

  it('devuelve lo guardado por clave y 0 si no hay nada', () => {
    saveScrollPosition('a', 120)
    expect(getScrollPosition('a')).toBe(120)
    expect(getScrollPosition('b')).toBe(0)
  })

  it('guardar 0 olvida la posición', () => {
    saveScrollPosition('a', 120)
    saveScrollPosition('a', 0)
    expect(getScrollPosition('a')).toBe(0)
  })
})

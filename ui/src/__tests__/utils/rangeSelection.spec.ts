import { describe, expect, it } from 'vitest'
import { rangeIds } from '@/utils/rangeSelection'

describe('rangeIds (#747)', () => {
  const ids = [10, 20, 30, 40]
  it('devuelve el tramo en el orden de la lista, en ambos sentidos', () => {
    expect(rangeIds(ids, 20, 40)).toEqual([20, 30, 40])
    expect(rangeIds(ids, 40, 20)).toEqual([20, 30, 40])
  })
  it('sin ancla visible solo marca la fila pulsada', () => {
    expect(rangeIds(ids, null, 30)).toEqual([30])
    expect(rangeIds(ids, 99, 30)).toEqual([30])
  })
})

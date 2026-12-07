/**
 * P09b (#428): wrappers del EQ de reproducción.
 *
 * La vista nunca llama a `invoke`: este módulo es la única puerta. Los tests
 * fijan la normalización defensiva (tipos, límites y plano) y que el payload
 * enviado al backend ya viene acotado.
 */
import { describe, it, expect } from 'vitest'
import {
  EQ_MAX_BANDS,
  EQ_MAX_FREQUENCY_HZ,
  EQ_MAX_GAIN_DB,
  EQ_MAX_Q,
  EQ_MIN_FREQUENCY_HZ,
  EQ_MIN_Q,
  createDefaultEqBand,
  normalizePlayerEqBand,
  normalizePlayerEqSettings,
} from '@/api/settings'

describe('player EQ wrappers (#428)', () => {
  it('clamps fields and caps the curve at ten bands', () => {
    const normalized = normalizePlayerEqSettings({
      bands: Array.from({ length: EQ_MAX_BANDS + 3 }, () => ({
        kind: 'peak',
        frequency_hz: 99_999,
        q: 99,
        gain_db: -99,
      })),
    })

    expect(normalized.bands).toHaveLength(EQ_MAX_BANDS)
    expect(normalized.bands[0].frequency_hz).toBe(EQ_MAX_FREQUENCY_HZ)
    expect(normalized.bands[0].q).toBe(EQ_MAX_Q)
    expect(normalized.bands[0].gain_db).toBe(-EQ_MAX_GAIN_DB)
  })

  it('accepts only engine band kinds and drops gain from pass bands', () => {
    expect(normalizePlayerEqBand({ kind: 'low_shelf', frequency_hz: 120, q: 0.7, gain_db: 3 })).toEqual({
      kind: 'low_shelf',
      frequency_hz: 120,
      q: 0.7,
      gain_db: 3,
    })
    expect(normalizePlayerEqBand({ kind: 'not-a-kind', frequency_hz: 1, q: 0, gain_db: 1 })).toEqual({
      kind: 'peak',
      frequency_hz: EQ_MIN_FREQUENCY_HZ,
      q: EQ_MIN_Q,
      gain_db: 1,
    })
    expect(normalizePlayerEqBand({ kind: 'low_pass', frequency_hz: 80, q: 1, gain_db: 9 }).gain_db).toBe(0)
    expect(normalizePlayerEqBand({ kind: 'high_pass', frequency_hz: 80, q: 1, gain_db: -9 }).gain_db).toBe(0)
    expect(createDefaultEqBand()).toEqual({
      kind: 'peak',
      frequency_hz: 1000,
      q: Math.SQRT1_2,
      gain_db: 0,
    })
  })
})

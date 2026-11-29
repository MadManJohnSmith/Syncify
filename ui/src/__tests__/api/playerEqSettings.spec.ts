/**
 * P09b (#428): wrappers del EQ de reproducción.
 *
 * La vista nunca llama a `invoke`: este módulo es la única puerta. Los tests
 * fijan la normalización defensiva (tipos, límites y plano) y que el payload
 * enviado al backend ya viene acotado.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'
import {
  EQ_MAX_BANDS,
  EQ_MAX_FREQUENCY_HZ,
  EQ_MAX_GAIN_DB,
  EQ_MAX_Q,
  EQ_MIN_FREQUENCY_HZ,
  EQ_MIN_Q,
  createDefaultEqBand,
  getPlayerEqSettings,
  normalizePlayerEqBand,
  normalizePlayerEqSettings,
  setPlayerEqSettings,
} from '@/api/settings'
import { invoke } from '@tauri-apps/api/core'
import { mockInvoke, resetMocks } from '../setup'

describe('player EQ wrappers (#428)', () => {
  beforeEach(() => {
    resetMocks()
    vi.mocked(invoke).mockClear()
  })

  it('normalizes an empty or missing payload to flat', async () => {
    mockInvoke(() => null)
    expect(await getPlayerEqSettings()).toEqual({ bands: [] })

    mockInvoke(() => ({}))
    expect(await getPlayerEqSettings()).toEqual({ bands: [] })

    mockInvoke(() => ({ bands: 'not-an-array' }))
    expect(await getPlayerEqSettings()).toEqual({ bands: [] })
  })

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

  it('reads and persists the curve through the IPC wrappers', async () => {
    mockInvoke((command, args) => {
      if (command === 'get_player_eq_settings') {
        return { bands: [{ kind: 'peak', frequency_hz: 1200, q: 1.4, gain_db: 4.5 }] }
      }
      if (command === 'set_player_eq_settings') {
        return (args as { settings: unknown }).settings
      }
      return null
    })

    expect(await getPlayerEqSettings()).toEqual({
      bands: [{ kind: 'peak', frequency_hz: 1200, q: 1.4, gain_db: 4.5 }],
    })

    const saved = await setPlayerEqSettings({
      bands: [{ kind: 'peak', frequency_hz: 50_000, q: 0.01, gain_db: 30 }],
    })
    expect(saved).toEqual({
      bands: [{ kind: 'peak', frequency_hz: EQ_MAX_FREQUENCY_HZ, q: EQ_MIN_Q, gain_db: EQ_MAX_GAIN_DB }],
    })
    expect(invoke).toHaveBeenCalledWith('set_player_eq_settings', {
      settings: saved,
    })
  })

  it('treats a null write response as a successful echo of the payload', async () => {
    mockInvoke((command) => (command === 'set_player_eq_settings' ? null : null))

    const saved = await setPlayerEqSettings({
      bands: [{ kind: 'peak', frequency_hz: 1000, q: 1, gain_db: 3 }],
    })
    expect(saved.bands).toHaveLength(1)
    expect(saved.bands[0].gain_db).toBe(3)
  })
})

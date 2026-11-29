/**
 * composition.spec.ts (WK03b, #434)
 *
 * The wrapper is the single door to the Rust preference: it must invoke the
 * two additive commands, send the mode in the documented shape and never let a
 * malformed backend payload crash or silently enable acceleration.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import {
  getCompositionMode,
  setCompositionMode,
  normalizeCompositionMode,
  isCompositionMode,
} from '@/api/composition'
import { invoke } from '@tauri-apps/api/core'
import { mockInvoke, resetMocks } from '../setup'

describe('composition API wrapper', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('reads the bare wire string the backend serializes', async () => {
    mockInvoke(cmd => (cmd === 'get_composition_mode' ? 'auto' : null))

    await expect(getCompositionMode()).resolves.toBe('auto')
    expect(invoke).toHaveBeenCalledWith('get_composition_mode')
  })

  it('accepts a { mode } envelope and unknown payloads fall back to compatible', async () => {
    mockInvoke(cmd => (cmd === 'get_composition_mode' ? { mode: 'accelerated' } : null))
    await expect(getCompositionMode()).resolves.toBe('accelerated')

    mockInvoke(cmd => (cmd === 'get_composition_mode' ? { mode: 'acelerado' } : null))
    await expect(getCompositionMode()).resolves.toBe('compatible')

    mockInvoke(cmd => (cmd === 'get_composition_mode' ? null : null))
    await expect(getCompositionMode()).resolves.toBe('compatible')
  })

  it('saves through set_composition_mode with the canonical argument name', async () => {
    mockInvoke(cmd => (cmd === 'set_composition_mode' ? 'auto' : null))

    await expect(setCompositionMode('auto')).resolves.toBe('auto')
    expect(invoke).toHaveBeenCalledWith('set_composition_mode', { mode: 'auto' })
  })

  it('only accepts the three documented modes', () => {
    expect(isCompositionMode('compatible')).toBe(true)
    expect(isCompositionMode('auto')).toBe(true)
    expect(isCompositionMode('accelerated')).toBe(true)
    expect(isCompositionMode('acelerado')).toBe(false)
    expect(isCompositionMode('')).toBe(false)
    expect(normalizeCompositionMode('Accelerated')).toBe('compatible')
  })
})

/**
 * composition.spec.ts (WK03b, #434)
 *
 * The wrapper is the single door to the Rust preference: it must invoke the
 * two additive commands, send the mode in the documented shape and never let a
 * malformed backend payload crash or silently enable acceleration.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { getCompositionMode } from '@/api/composition'
import { mockInvoke, resetMocks } from '../setup'

describe('composition API wrapper', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('accepts a { mode } envelope and unknown payloads fall back to compatible', async () => {
    mockInvoke(cmd => (cmd === 'get_composition_mode' ? { mode: 'accelerated' } : null))
    await expect(getCompositionMode()).resolves.toBe('accelerated')

    mockInvoke(cmd => (cmd === 'get_composition_mode' ? { mode: 'acelerado' } : null))
    await expect(getCompositionMode()).resolves.toBe('compatible')

    mockInvoke(cmd => (cmd === 'get_composition_mode' ? null : null))
    await expect(getCompositionMode()).resolves.toBe('compatible')
  })
})

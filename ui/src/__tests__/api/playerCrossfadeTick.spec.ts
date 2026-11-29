/**
 * #137: `player:tick` carries the engine's crossfade state. The wrapper maps
 * it untouched and treats a payload without it (older backend) as `off`.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { onPlayerTick, type PlayerTick } from '@/api/player'
import { TauriEvents } from '@/api/tauri'
import { emitMockEvent, resetMocks } from '../setup'
import { crossfadeEngineLabel } from '@/composables/playerCrossfadeState'

describe('player:tick crossfade state (#137)', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('maps the crossfade field and defaults a missing one to off', async () => {
    const ticks: PlayerTick[] = []
    await onPlayerTick(tick => ticks.push(tick))

    emitMockEvent(TauriEvents.PLAYER_TICK, {
      seq: 3,
      state: 'playing',
      position_sec: 1.5,
      duration_sec: 200,
      crossfade: 'mixing',
    })
    emitMockEvent(TauriEvents.PLAYER_TICK, {
      seq: 3,
      state: 'playing',
      position_sec: 1.75,
      duration_sec: 200,
    })

    expect(ticks.map(t => t.crossfade)).toEqual(['mixing', 'off'])
    expect(ticks[0]).toMatchObject({ seq: 3, positionSec: 1.5, durationSec: 200 })
  })

  it('labels every visible engine state and hides off', () => {
    expect(crossfadeEngineLabel('off')).toBeNull()
    expect(crossfadeEngineLabel(null)).toBeNull()
    expect(crossfadeEngineLabel('waiting')).toBe('Waiting for the next track')
    expect(crossfadeEngineLabel('armed')).toBe('Blend ready for the next track')
    expect(crossfadeEngineLabel('mixing')).toBe('Blending now')
    expect(crossfadeEngineLabel('gapless')).toBe('Next transition stays gapless')
  })
})

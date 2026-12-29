import { describe, it, expect } from 'vitest'
import { formatTrackDuration } from '../playerTrack'

describe('formatTrackDuration', () => {
  it('preserves default behavior (empty="—", rounding="floor", showHours=true)', () => {
    expect(formatTrackDuration(null)).toBe('—')
    expect(formatTrackDuration(undefined)).toBe('—')
    expect(formatTrackDuration(0)).toBe('—')
    expect(formatTrackDuration(-5000)).toBe('—')
    expect(formatTrackDuration(Number.NaN)).toBe('—')
    expect(formatTrackDuration(500)).toBe('0:00')
    expect(formatTrackDuration(185_900)).toBe('3:05')
    expect(formatTrackDuration(3_661_000)).toBe('1:01:01')
  })

  it('supports custom empty fallback', () => {
    expect(formatTrackDuration(null, { empty: '0:00' })).toBe('0:00')
    expect(formatTrackDuration(0, { empty: '0:00' })).toBe('0:00')
    expect(formatTrackDuration(undefined, { empty: '0:00' })).toBe('0:00')
  })

  it('supports rounding: "round" and showHours: false', () => {
    expect(formatTrackDuration(185_600, { rounding: 'round' })).toBe('3:06')
    expect(formatTrackDuration(3_661_600, { rounding: 'round' })).toBe('1:01:02')
    expect(formatTrackDuration(3_661_000, { showHours: false })).toBe('61:01')
    expect(formatTrackDuration(3_661_600, { rounding: 'round', showHours: false })).toBe('61:02')
    expect(formatTrackDuration(null, { empty: '0:00', showHours: false })).toBe('0:00')
  })
})

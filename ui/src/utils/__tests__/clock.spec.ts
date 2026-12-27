import { describe, it, expect } from 'vitest'
import { formatClock } from '../clock'

describe('formatClock', () => {
  it('formats standard playback durations with default options (floor, showHours=true)', () => {
    expect(formatClock(0)).toBe('0:00')
    expect(formatClock(-10)).toBe('0:00')
    expect(formatClock(Number.NaN)).toBe('0:00')
    expect(formatClock(Number.POSITIVE_INFINITY)).toBe('0:00')
    expect(formatClock(5.9)).toBe('0:05')
    expect(formatClock(65)).toBe('1:05')
    expect(formatClock(3661)).toBe('1:01:01')
  })

  it('supports rounding: "round" for fractional seconds', () => {
    expect(formatClock(5.6, { rounding: 'round' })).toBe('0:06')
    expect(formatClock(59.6, { rounding: 'round' })).toBe('1:00')
    expect(formatClock(3599.6, { rounding: 'round' })).toBe('1:00:00')
    expect(formatClock(0.4, { rounding: 'round' })).toBe('0:00')
  })

  it('supports showHours: false to keep total minutes in m:ss format', () => {
    expect(formatClock(3661, { showHours: false })).toBe('61:01')
    expect(formatClock(7200, { showHours: false })).toBe('120:00')
    expect(formatClock(3599.6, { rounding: 'round', showHours: false })).toBe('60:00')
  })
})

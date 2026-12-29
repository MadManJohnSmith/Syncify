import { describe, expect, it } from 'vitest'
import {
  formatClockValuetext,
  formatCrossfadeValuetext,
  formatDecibelsValuetext,
  formatLufsValuetext,
  formatPercentValuetext,
  formatScaleValuetext,
  formatVolumeValuetext,
} from '@/utils/sliderValuetext'

describe('sliderValuetext formatters', () => {
  describe('formatVolumeValuetext', () => {
    it('returns "Muted" when muted regardless of volume level', () => {
      expect(formatVolumeValuetext(0.73, true)).toBe('Muted')
      expect(formatVolumeValuetext(0, true)).toBe('Muted')
      expect(formatVolumeValuetext(1, true)).toBe('Muted')
    })

    it('formats 0–1 volume as rounded percentage when unmuted', () => {
      expect(formatVolumeValuetext(0, false)).toBe('0%')
      expect(formatVolumeValuetext(0.73, false)).toBe('73%')
      expect(formatVolumeValuetext(0.734, false)).toBe('73%')
      expect(formatVolumeValuetext(0.736, false)).toBe('74%')
      expect(formatVolumeValuetext(1, false)).toBe('100%')
    })

    it('clamps out-of-range and non-finite volumes safely', () => {
      expect(formatVolumeValuetext(-0.5, false)).toBe('0%')
      expect(formatVolumeValuetext(1.5, false)).toBe('100%')
      expect(formatVolumeValuetext(Number.NaN, false)).toBe('0%')
      expect(formatVolumeValuetext(Number.POSITIVE_INFINITY, false)).toBe('0%')
    })
  })

  describe('formatPercentValuetext', () => {
    it('formats percentages with % suffix', () => {
      expect(formatPercentValuetext(0)).toBe('0%')
      expect(formatPercentValuetext(40)).toBe('40%')
      expect(formatPercentValuetext(60)).toBe('60%')
      expect(formatPercentValuetext(100)).toBe('100%')
      expect(formatPercentValuetext(59.6)).toBe('60%')
      expect(formatPercentValuetext(Number.NaN)).toBe('0%')
    })
  })

  describe('formatLufsValuetext', () => {
    it('formats LUFS with one decimal place', () => {
      expect(formatLufsValuetext(-14)).toBe('-14.0 LUFS')
      expect(formatLufsValuetext(-14.5)).toBe('-14.5 LUFS')
      expect(formatLufsValuetext(-23)).toBe('-23.0 LUFS')
      expect(formatLufsValuetext(-9)).toBe('-9.0 LUFS')
      expect(formatLufsValuetext(-0)).toBe('0.0 LUFS')
      expect(formatLufsValuetext(Number.NaN)).toBe('0.0 LUFS')
    })
  })

  describe('formatDecibelsValuetext', () => {
    it('formats positive, zero, and negative decibels with sign', () => {
      expect(formatDecibelsValuetext(2.5)).toBe('+2.5 dB')
      expect(formatDecibelsValuetext(3)).toBe('+3 dB')
      expect(formatDecibelsValuetext(0)).toBe('0 dB')
      expect(formatDecibelsValuetext(-0)).toBe('0 dB')
      expect(formatDecibelsValuetext(-2.5)).toBe('-2.5 dB')
      expect(formatDecibelsValuetext(-6)).toBe('-6 dB')
      expect(formatDecibelsValuetext(Number.NaN)).toBe('0 dB')
    })
  })

  describe('formatCrossfadeValuetext', () => {
    it('returns "Off" for 0, negative, or non-finite seconds', () => {
      expect(formatCrossfadeValuetext(0)).toBe('Off')
      expect(formatCrossfadeValuetext(-1)).toBe('Off')
      expect(formatCrossfadeValuetext(Number.NaN)).toBe('Off')
    })

    it('formats positive durations with one decimal place and "seconds"', () => {
      expect(formatCrossfadeValuetext(0.5)).toBe('0.5 seconds')
      expect(formatCrossfadeValuetext(4)).toBe('4.0 seconds')
      expect(formatCrossfadeValuetext(6.5)).toBe('6.5 seconds')
      expect(formatCrossfadeValuetext(12)).toBe('12.0 seconds')
    })
  })

  describe('formatScaleValuetext', () => {
    it('formats bounded scale ratings', () => {
      expect(formatScaleValuetext(8, 10)).toBe('8 of 10')
      expect(formatScaleValuetext(0, 10)).toBe('0 of 10')
      expect(formatScaleValuetext(Number.NaN, 10)).toBe('0 of 10')
    })
  })

  describe('formatClockValuetext', () => {
    it('formats elapsed and total clock time using formatClock', () => {
      expect(formatClockValuetext(83, 245)).toBe('1:23 of 4:05')
      expect(formatClockValuetext(0, 180)).toBe('0:00 of 3:00')
      expect(formatClockValuetext(3661, 7200)).toBe('1:01:01 of 2:00:00')
      expect(formatClockValuetext(-5, Number.NaN)).toBe('0:00 of 0:00')
    })
  })
})

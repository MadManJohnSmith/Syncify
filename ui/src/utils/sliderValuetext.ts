import { formatClock } from './clock'

function safeFinite(value: number, fallback = 0): number {
  return Number.isFinite(value) ? value : fallback
}

/** Format a 0–100 percentage value for `aria-valuetext` (e.g. `"60%"`). */
export function formatPercentValuetext(percent: number): string {
  const rounded = Math.round(safeFinite(percent))
  return `${rounded}%`
}

/** Format a 0–1 audio volume level and mute state for `aria-valuetext` (`"Muted"` or `"73%"`). */
export function formatVolumeValuetext(volume: number, muted: boolean): string {
  if (muted) return 'Muted'
  const clamped = Math.min(1, Math.max(0, safeFinite(volume)))
  return formatPercentValuetext(clamped * 100)
}

/** Format a target loudness value in LUFS for `aria-valuetext` (e.g. `"-14.0 LUFS"`). */
export function formatLufsValuetext(lufs: number): string {
  const safe = safeFinite(lufs)
  const normalized = Object.is(safe, -0) ? 0 : safe
  return `${normalized.toFixed(1)} LUFS`
}

/** Format a signed decibel gain value for `aria-valuetext` (e.g. `"+2.5 dB"`, `"0 dB"`, `"-3 dB"`). */
export function formatDecibelsValuetext(db: number): string {
  const safe = safeFinite(db)
  if (safe === 0) return '0 dB'
  const formatted = Number.isInteger(safe) ? String(safe) : safe.toFixed(1)
  return safe > 0 ? `+${formatted} dB` : `${formatted} dB`
}

/** Format a crossfade duration in seconds for `aria-valuetext` (`"Off"` or `"4.0 seconds"`). */
export function formatCrossfadeValuetext(seconds: number): string {
  const safe = safeFinite(seconds)
  if (safe <= 0) return 'Off'
  return `${safe.toFixed(1)} seconds`
}

/** Format a bounded scale rating for `aria-valuetext` (e.g. `"8 of 10"`). */
export function formatScaleValuetext(value: number, max: number): string {
  return `${safeFinite(value)} of ${safeFinite(max)}`
}

/** Format elapsed and total playback clock time for `aria-valuetext` (e.g. `"1:23 of 4:05"`). */
export function formatClockValuetext(currentSec: number, durationSec: number): string {
  return `${formatClock(currentSec)} of ${formatClock(durationSec)}`
}

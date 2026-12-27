export interface FormatClockOptions {
    /** How fractional seconds are rounded to whole seconds. Defaults to `'floor'`. */
    rounding?: 'floor' | 'round'
    /** Whether to emit `h:mm:ss` at or above 1 hour (`true`) or keep `m:ss` (`false`). Defaults to `true`. */
    showHours?: boolean
}

/** Reloj de reproducción: `m:ss`, o `h:mm:ss` a partir de una hora (PL-57). */
export function formatClock(sec: number, options: FormatClockOptions = {}): string {
    if (!Number.isFinite(sec) || sec <= 0) return '0:00'
    const { rounding = 'floor', showHours = true } = options
    const total = rounding === 'round' ? Math.round(sec) : Math.floor(sec)
    const s = String(total % 60).padStart(2, '0')
    if (!showHours) {
        return `${Math.floor(total / 60)}:${s}`
    }
    const h = Math.floor(total / 3600)
    const m = Math.floor((total % 3600) / 60)
    return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`
}

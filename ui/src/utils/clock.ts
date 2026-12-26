/** Reloj de reproducción: `m:ss`, o `h:mm:ss` a partir de una hora (PL-57). */
export function formatClock(sec: number): string {
    if (!Number.isFinite(sec) || sec <= 0) return '0:00'
    const total = Math.floor(sec)
    const h = Math.floor(total / 3600)
    const m = Math.floor((total % 3600) / 60)
    const s = String(total % 60).padStart(2, '0')
    return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`
}

/** Calidad pedida y entregada de una fila, y la que se puede elegir por trabajo. */

/** Calidades que se pueden pedir para un trabajo (#767), en el vocabulario de la cola. */
export type JobQuality = 'hires' | 'lossless' | 'high'

/**
 * C-11/D-19: la tabla única de niveles de calidad. Ajustes, onboarding,
 * Downloads, el panel de trabajos, los filtros y el botón partido leen sus
 * nombres de aquí. El nivel con pérdida es «320 kbps» (MP3 en Qobuz, AAC en
 * Tidal), no siempre AAC.
 */
export const QUALITY_TIERS: Readonly<Record<JobQuality, { short: string; long: string; spec: string }>> = {
    hires: { short: 'Hi-Res', long: 'Hi-Res Lossless', spec: '24-bit, up to 192 kHz FLAC' },
    lossless: { short: 'Lossless', long: 'Lossless (CD)', spec: '16-bit / 44.1 kHz FLAC' },
    high: { short: '320 kbps', long: '320 kbps (lossy)', spec: '320 kbps MP3 or AAC' },
}

/** Nombre largo de un nivel, con `Default` para «lo que digan los Ajustes». */
export function qualityTierLabel(value: string | null | undefined): string {
    if (!value) return 'Default'
    if (value === 'any') return 'Any'
    return QUALITY_TIERS[value as JobQuality]?.long ?? value
}

export const JOB_QUALITY_OPTIONS: ReadonlyArray<{ value: JobQuality; label: string; description: string }> = (
    ['hires', 'lossless', 'high'] as const
).map((value) => ({ value, label: QUALITY_TIERS[value].short, description: QUALITY_TIERS[value].spec }))

const RANK: Record<string, number> = { high: 1, lossless: 2, hires: 3, any: 3 }

/**
 * La calidad de un trabajo solo puede bajar respecto al tope de Ajustes: el
 * resolver la recorta, así que ofrecer algo por encima sería mentir.
 */
export function isAboveCeiling(value: JobQuality, ceiling: string): boolean {
    return RANK[value] > (RANK[ceiling] ?? RANK.any)
}

export function qualityName(value: string): string {
    return JOB_QUALITY_OPTIONS.find((option) => option.value === value)?.label ?? value
}

/** Etiqueta de la calidad pedida; `Default` es «lo que digan los Ajustes». */
export function formatQualityLabel(q: string | null | undefined): string {
    if (!q) return 'Default'
    const upper = q.toUpperCase()
    if (upper.includes('24-192') || upper.includes('24/192') || upper.includes('24-96') || upper.includes('HI_RES') || upper.includes('HIRES')) {
        return QUALITY_TIERS.hires.long
    }
    if (upper.includes('16-44') || upper.includes('16/44') || upper === 'LOSSLESS' || upper === 'FLAC') {
        return QUALITY_TIERS.lossless.long
    }
    if (upper.includes('320') || upper === 'HIGH' || upper === 'LOSSY' || upper.includes('AAC') || upper.includes('MP3')) {
        return QUALITY_TIERS.high.long
    }
    return q
}

export interface PhysicalQualityItem {
    effective_quality?: string | null
    effectiveQuality?: string | null
    effective_format?: string | null
    effectiveFormat?: string | null
    bit_depth?: number | null
    bitDepth?: number | null
    sample_rate?: number | null
    sampleRate?: number | null
    file_format?: string | null
}

const LOSSY_FORMATS = ['AAC', 'MP3', 'OGG', 'OPUS']

/**
 * #736: lo que hay en el fichero entregado, o `null` si no consta. La fila
 * puede traer aún la etiqueta despachada (la petición recortada) en
 * `effective_quality`: solo se acepta si describe un fichero; si no, manda el
 * libro de entregas (`file_format`, `bit_depth`, `sample_rate`).
 */
export function deliveredSpec(item: PhysicalQualityItem): string | null {
    const effQ = item.effective_quality || item.effectiveQuality || ''
    const effFmt = (item.effective_format || item.effectiveFormat || '').toUpperCase()
    if (/\d+-bit/i.test(effQ)) return effQ
    const kbps = effQ.match(/(\d+)\s*kbps/i)
    if (kbps || LOSSY_FORMATS.includes(effFmt)) {
        const format = effFmt || 'AAC'
        return kbps ? `${format} ${kbps[1]} kbps` : format
    }
    const bitDepth = item.bit_depth || item.bitDepth
    const sampleRate = item.sample_rate || item.sampleRate
    if (!bitDepth || !sampleRate) return null
    const khz = sampleRate > 1000 ? (sampleRate / 1000).toFixed(1) : sampleRate
    return `${item.file_format || effFmt || 'FLAC'} ${bitDepth}-bit / ${khz}kHz`
}

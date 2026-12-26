/**
 * Vista de 10 bandas del ecualizador: las mismas bandas `peak` del motor, a una
 * octava entre sí, con ajustes predefinidos. No es otro ecualizador: lo que se
 * guarda es la lista de bandas paramétricas de siempre.
 */
import { createDefaultEqBand } from '@/api/settings'
import type { PlayerEqBand } from '@/api/types'

export const GRAPHIC_EQ_FREQUENCIES = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000] as const
/** Q de una banda de una octava. */
export const GRAPHIC_EQ_Q = 1.41
export const GRAPHIC_EQ_MAX_GAIN_DB = 12

export const EQ_PRESETS: ReadonlyArray<{ id: string; label: string; gains: readonly number[] }> = [
    { id: 'flat', label: 'Flat', gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
    { id: 'bass-boost', label: 'Bass boost', gains: [6, 5, 4, 2, 0, 0, 0, 0, 0, 0] },
    { id: 'treble-boost', label: 'Treble boost', gains: [0, 0, 0, 0, 0, 1, 2, 4, 5, 6] },
    { id: 'vocal', label: 'Vocal', gains: [-2, -2, -1, 1, 3, 4, 3, 2, 0, -1] },
    { id: 'loudness', label: 'Loudness', gains: [5, 4, 2, 0, -1, -1, 0, 2, 4, 5] },
    { id: 'rock', label: 'Rock', gains: [4, 3, 2, 0, -1, -1, 1, 2, 3, 4] },
    { id: 'classical', label: 'Classical', gains: [3, 2, 1, 0, 0, 0, -1, -1, 1, 2] },
]

export function graphicBands(gains: readonly number[]): PlayerEqBand[] {
    return GRAPHIC_EQ_FREQUENCIES.map((frequency, i) => ({
        ...createDefaultEqBand(frequency),
        kind: 'peak' as const,
        q: GRAPHIC_EQ_Q,
        gain_db: gains[i] ?? 0,
    }))
}

/**
 * Ganancias de los 10 controles para la curva guardada: ceros si está vacía y
 * `null` si es una curva paramétrica propia, que estos controles no representan
 * (otras bandas, o ganancias fuera de su recorrido).
 */
export function graphicGains(bands: readonly PlayerEqBand[]): number[] | null {
    if (bands.length === 0) return GRAPHIC_EQ_FREQUENCIES.map(() => 0)
    const matches = bands.length === GRAPHIC_EQ_FREQUENCIES.length && bands.every((band, i) =>
        band.kind === 'peak'
        && Math.abs(band.frequency_hz - GRAPHIC_EQ_FREQUENCIES[i]) < 0.5
        && Math.abs(band.q - GRAPHIC_EQ_Q) < 0.01
        && Math.abs(band.gain_db) <= GRAPHIC_EQ_MAX_GAIN_DB)
    return matches ? bands.map(band => band.gain_db) : null
}

export function matchingPreset(gains: readonly number[] | null): string {
    const found = gains && EQ_PRESETS.find(p => p.gains.every((g, i) => Math.abs(g - gains[i]) < 0.05))
    return found ? found.id : 'custom'
}

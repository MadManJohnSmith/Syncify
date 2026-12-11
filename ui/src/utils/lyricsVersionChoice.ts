/**
 * Elección de la versión de letra a mostrar (#793).
 *
 * Orden de calidad: sílaba > palabra > línea > texto plano. Un Pin del usuario
 * gana siempre (#439/#441); sin Pin manda la calidad. Es el mismo orden que usa
 * el motor (`sync_level_rank` en `services/lyrics_versions.rs`), de modo que
 * la UI no discrepa de la versión activa que sirve `get_lyrics`.
 */

export type LyricsQuality = 'syllable' | 'word' | 'line' | 'plain' | 'none';

/** Lo mínimo que hace falta de una versión para ordenarla; `LyricsVersion` y `Lyrics` lo cumplen. */
export interface QualityRanked {
    sync_level?: string | null;
    pinned?: boolean;
    active?: boolean;
    obtained_at?: string | null;
}

/** 0 = mejor. Un nivel desconocido cuenta como texto plano, igual que en el motor. */
export function lyricsQualityRank(level: string | null | undefined): number {
    switch ((level ?? '').trim().toLowerCase()) {
        case 'syllable': return 0;
        case 'word': return 1;
        case 'line': return 2;
        default: return 3;
    }
}

function compareByQuality(a: QualityRanked, b: QualityRanked): number {
    return (
        lyricsQualityRank(a.sync_level) - lyricsQualityRank(b.sync_level)
        // A igual calidad el motor ya desempató por idioma y Fuente: la activa gana.
        || Number(Boolean(b.active)) - Number(Boolean(a.active))
        || (b.obtained_at ?? '').localeCompare(a.obtained_at ?? '')
    );
}

/** Copia ordenada de mejor a peor calidad; estable en los empates totales. */
export function orderVersionsByQuality<T extends QualityRanked>(versions: readonly T[]): T[] {
    return [...versions].sort(compareByQuality);
}

/**
 * La versión que debe verse: la fijada si existe (la mejor de las fijadas si
 * por error hubiera varias) y, si no, la de mejor calidad. `null` sin candidatas.
 */
export function pickBestLyricsVersion<T extends QualityRanked>(versions: readonly T[]): T | null {
    if (versions.length === 0) return null;
    const pinned = versions.filter(version => version.pinned);
    return orderVersionsByQuality(pinned.length > 0 ? pinned : versions)[0];
}

export type LyricsSelectionReason = 'pinned' | 'best';

/** Por qué la versión elegida es la que es; alimenta el tooltip del badge del reproductor. */
export function describeLyricsSelection<T extends QualityRanked>(
    versions: readonly T[],
): { version: T; reason: LyricsSelectionReason } | null {
    const version = pickBestLyricsVersion(versions);
    if (!version) return null;
    return { version, reason: version.pinned ? 'pinned' : 'best' };
}

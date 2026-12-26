/**
 * Tipo de letra de la Versión activa.
 *
 * El tipo no es una propiedad del formato: sale del Nivel de sincronía de la
 * versión que la regla de Versión activa eligió (Pin, luego Nivel, luego
 * idioma/Fuente). `synced` cubre sílaba y palabra, `timed` la línea con
 * timings y `plain` el texto sin marcas. Sin versión activa no hay tipo que
 * afirmar: se devuelve `unknown`, nunca un valor inventado.
 *
 * Las proyecciones de biblioteca ya derivan el tipo en SQL
 * (`active_lyrics_type_sql`); aquí se acepta ese mismo vocabulario para que
 * una fila de biblioteca y la versión cargada por `get_lyrics` opinen igual.
 */

export type ActiveLyricsType = 'synced' | 'timed' | 'plain' | 'instrumental' | 'unknown';

export interface LyricsTypeSignals {
    /** `sync_level` de la Versión activa (`syllable`, `word`, `line`, `none`). */
    syncLevel?: string | null;
    /** `lyrics_type` ya derivado por una consulta de biblioteca. */
    lyricsType?: string | null;
    /** Contenido de la versión, para distinguir `plain` de `none`. */
    hasContent?: boolean | null;
}

/** PL-62: un solo juego de nombres en todas las vistas: Syllable, Word, Line, Plain. */
const LABELS: Record<ActiveLyricsType, string> = {
    synced: 'Word',
    timed: 'Line',
    plain: 'Plain',
    instrumental: 'Instrumental',
    unknown: 'Unknown',
};

/** Nombre de un Nivel de sincronía almacenado (`syllable`, `word`, `line`, `none`). */
export function syncLevelLabel(level: string | null | undefined): string {
    const key = (level ?? '').trim().toLowerCase();
    if (key === 'syllable') return 'Syllable';
    if (key === 'word') return 'Word';
    if (key === 'line') return 'Line';
    return 'Plain';
}

/** Etiqueta sin ambigüedad para el tipo activo. */
export function lyricsTypeLabel(type: ActiveLyricsType): string {
    return LABELS[type];
}

/**
 * Deriva el tipo de letra de la Versión activa a partir de la señal más
 * específica disponible. `syncLevel` manda cuando existe; si no, se usa el
 * `lyricsType` que ya derivó la consulta de biblioteca. Cualquier señal
 * ausente o irreconocible cae en `unknown`.
 */
export function deriveActiveLyricsType(signals: LyricsTypeSignals): ActiveLyricsType {
    const derived = (signals.lyricsType ?? '').trim().toLowerCase();
    const level = (signals.syncLevel ?? '').trim().toLowerCase();
    if (derived === 'instrumental' && (level === '' || level === 'none')) return 'instrumental';
    if (level === 'syllable' || level === 'word') return 'synced';
    if (level === 'line') return 'timed';
    if (level === 'none') return signals.hasContent ? 'plain' : 'unknown';

    if (derived === 'synced') return 'synced';
    if (derived === 'timed') return 'timed';
    if (derived === 'plain' || derived === 'unsynced') return 'plain';

    return 'unknown';
}

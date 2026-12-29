/**
 * Modelo de presentación de las letras del reproductor completo (#793).
 *
 * Todo aquí es puro y se prueba sin DOM: de la letra almacenada sale un
 * documento (calidad real + líneas), de las líneas una lista de elementos con
 * las pausas instrumentales, y de la posición de reproducción el elemento
 * activo, la distancia que atenúa al resto y el relleno de cada sílaba.
 */
import type { Lyrics } from '../api/types';
import {
    findActiveWordIndex,
    parseLrc,
    resolveWordEndSec,
    wordFillPercent,
    type BackingLine,
    type LyricWord,
    type ParsedLyricLine,
} from './lrcParser';
import type { LyricsQuality } from './lyricsVersionChoice';
import { isTtmlDocument, parseTtml, ttmlCredit, ttmlPlainText, type LyricsCredit } from './ttmlParser';

export interface LyricsDocument {
    /** Calidad con la que se pinta de verdad; no la etiqueta almacenada. */
    quality: LyricsQuality;
    lines: ParsedLyricLine[];
    /** Texto sin marcas de tiempo; vacío si la letra está sincronizada. */
    plainText: string;
    /** Atribución que pide la Fuente; se muestra al final de la letra. */
    credit?: LyricsCredit;
}

type LyricsContent = Pick<Lyrics, 'content' | 'format' | 'sync_level' | 'vocal_ttml'>;

/** Metadatos LRC (`[ar:..]`, `[ti:..]`…) y sellos de tiempo sueltos que no son letra. */
function stripLrcNoise(content: string): string {
    return content
        .split(/\r?\n/)
        .map(line => line.replace(/\[\d{1,3}:\d{2}(?:[.:]\d{1,3})?\]|<\d{1,3}:\d{2}(?:[.:]\d{1,3})?>/g, ''))
        .filter(line => !/^\s*\[[a-z]+:[^\]]*\]\s*$/i.test(line))
        .join('\n')
        .replace(/[ \t]+$/gm, '')
        .replace(/\n{3,}/g, '\n\n')
        .trim();
}

/** Calidad de una letra con tiempos: sílaba solo si la versión lo declara y el contenido trae tiempos por segmento. */
function syncedQuality(lines: ParsedLyricLine[], declaredLevel: string | null | undefined): LyricsQuality {
    if (!lines.some(line => line.words.length > 0)) return 'line';
    return (declaredLevel ?? '').toLowerCase() === 'syllable' ? 'syllable' : 'word';
}

/** Texto con el que todas las vistas nombran una pista sin voz. */
export const INSTRUMENTAL_LABEL = 'Instrumental';

/**
 * PL-61: el motor guarda `format: 'instrumental'` (a veces sin texto) y el
 * diálogo de búsqueda guardaba `[Instrumental]` como texto plano.
 */
export function isInstrumentalLyrics(lyrics: { content?: string | null; format?: string | null } | null | undefined): boolean {
    if (!lyrics) return false;
    if (lyrics.format === 'instrumental') return true;
    return (lyrics.content ?? '').trim().toLowerCase() === '[instrumental]';
}

/** PL-65: dirección según la primera letra fuerte (hebreo, árabe y afines van de derecha a izquierda). */
export function textDirection(text: string): 'rtl' | 'ltr' {
    const strong = /[\p{L}]/u.exec(text)?.[0];
    return strong && /[\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFF]/.test(strong) ? 'rtl' : 'ltr';
}

export function buildLyricsDocument(lyrics: LyricsContent | null | undefined): LyricsDocument {
    const document = buildLyricsText(lyrics);
    const credit = lyrics?.vocal_ttml ? ttmlCredit(lyrics.vocal_ttml) : null;
    return credit ? { ...document, credit } : document;
}

/** ADR-0031: si la letra distingue cantantes o coros, las líneas salen de su TTML. */
function vocalLines(lyrics: LyricsContent | null | undefined): ParsedLyricLine[] {
    const lines = lyrics?.vocal_ttml ? parseTtml(lyrics.vocal_ttml) : [];
    return lines.some(line => line.voice || line.backing) ? lines : [];
}

function buildLyricsText(lyrics: LyricsContent | null | undefined): LyricsDocument {
    if (isInstrumentalLyrics(lyrics)) return { quality: 'plain', lines: [], plainText: INSTRUMENTAL_LABEL };
    const content = lyrics?.content ?? '';
    if (content.trim() === '') return { quality: 'none', lines: [], plainText: '' };

    const voiced = vocalLines(lyrics);
    if (voiced.length > 0) return { quality: syncedQuality(voiced, lyrics?.sync_level), lines: voiced, plainText: '' };

    const ttml = lyrics?.format === 'ttml' || isTtmlDocument(content);
    const lines = ttml ? parseTtml(content) : parseLrc(content);
    if (lines.some(line => line.text !== '' || line.backing)) {
        return { quality: syncedQuality(lines, lyrics?.sync_level), lines, plainText: '' };
    }

    const plainText = ttml ? ttmlPlainText(content) : stripLrcNoise(content);
    return plainText.trim() === ''
        ? { quality: 'none', lines: [], plainText: '' }
        : { quality: 'plain', lines: [], plainText };
}

/** Estrofas (separadas por línea en blanco) con sus líneas, para el texto plano. */
export function splitPlainStanzas(text: string): string[][] {
    return text
        .replace(/\r\n?/g, '\n')
        .split(/\n\s*\n/)
        .map(block => block.split('\n').map(line => line.trimEnd()).filter(line => line.trim() !== ''))
        .filter(stanza => stanza.length > 0);
}

// ---------------------------------------------------------------------------
// Elementos de la lista: líneas y pausas instrumentales
// ---------------------------------------------------------------------------

/** Un silencio de esta duración o más se pinta como pausa instrumental. */
export const INSTRUMENTAL_MIN_SEC = 5;

/** Línea con la que el motor marca el inicio de una pausa; no es un verso. */
const PAUSE_TEXT = '…';

export interface LyricsLineItem {
    kind: 'line';
    /** Índice de la línea en `LyricsDocument.lines`. */
    index: number;
    line: ParsedLyricLine;
    startSec: number;
}

export interface LyricsBreakItem {
    kind: 'break';
    startSec: number;
    endSec: number;
}

export type LyricsItem = LyricsLineItem | LyricsBreakItem;

export function lineEndSec(line: ParsedLyricLine): number | null {
    const own = mainEndSec(line);
    const backing = line.backing?.endSec;
    return backing === undefined ? own : Math.max(own ?? 0, backing);
}

function mainEndSec(line: ParsedLyricLine): number | null {
    if (typeof line.endSec === 'number') return line.endSec;
    const last = line.words[line.words.length - 1];
    return typeof last?.endSec === 'number' ? last.endSec : null;
}

/**
 * Líneas visibles más las pausas instrumentales entre ellas.
 *
 * Una pausa es el hueco entre el fin conocido de una línea, o una línea LRC
 * vacía o con solo «…» (las convenciones para marcar silencio), y el inicio de la
 * siguiente con texto, si dura `minBreakSec` o más. El silencio antes de la
 * primera línea es la intro. Las líneas de silencio nunca se pintan.
 */
export function buildLyricsItems(
    lines: readonly ParsedLyricLine[],
    minBreakSec: number = INSTRUMENTAL_MIN_SEC,
): LyricsItem[] {
    const items: LyricsItem[] = [];
    let previous: ParsedLyricLine | null = null;
    let blankMarker: number | null = null;

    const pushBreak = (start: number | null, end: number) => {
        if (start !== null && end - start >= minBreakSec) items.push({ kind: 'break', startSec: start, endSec: end });
    };

    lines.forEach((line, index) => {
        if (!line.backing && (line.text === '' || line.text === PAUSE_TEXT)) {
            blankMarker = blankMarker ?? line.timeSec;
            return;
        }
        if (previous === null) {
            pushBreak(0, line.timeSec);
        } else {
            const knownEnd = lineEndSec(previous);
            const start = blankMarker !== null && knownEnd !== null
                ? Math.max(blankMarker, knownEnd)
                : blankMarker ?? knownEnd;
            pushBreak(start, line.timeSec);
        }
        items.push({ kind: 'line', index, line, startSec: line.timeSec });
        previous = line;
        blankMarker = null;
    });
    return items;
}

/** Índice del elemento activo para una posición: el último que ya empezó; -1 antes del primero. */
export function findActiveItemIndex(items: readonly LyricsItem[], positionSec: number): number {
    let active = -1;
    for (let i = 0; i < items.length; i++) {
        if (items[i].startSec <= positionSec) active = i;
        else break;
    }
    return active;
}

export interface BackingSpan {
    /** Índice del elemento de la lista al que pertenecen los coros. */
    itemIndex: number;
    backing: BackingLine;
    /** Fin declarado o, sin él, el inicio de la siguiente línea; `null` si no hay. */
    endSec: number | null;
}

/** Tramos con coros. Van a su tiempo: pueden seguir cuando su línea ya pasó. */
export function backingSpans(items: readonly LyricsItem[]): BackingSpan[] {
    return items.flatMap((item, itemIndex) => {
        const backing = item.kind === 'line' ? item.line.backing : undefined;
        return backing ? [{ itemIndex, backing, endSec: backing.endSec ?? nextStartSec(items, itemIndex) }] : [];
    });
}

export function soundingBacking(spans: readonly BackingSpan[], positionSec: number): BackingSpan[] {
    return spans.filter(span => positionSec >= span.backing.startSec && (span.endSec === null || positionSec < span.endSec));
}

/**
 * Quién empieza a cantar en cada elemento, para un lector de pantalla (que no
 * ve el lado). Vacío si sigue el mismo; una letra sin voces no dice nada.
 */
export function voiceLabels(items: readonly LyricsItem[]): string[] {
    let current: ParsedLyricLine['voice'];
    return items.map((item) => {
        if (item.kind !== 'line' || item.line.text === '' || item.line.voice === current) return '';
        current = item.line.voice;
        if (current === 'group') return 'Everyone';
        return current === 'other' ? 'Other singer' : 'First singer';
    });
}

/** Pausa instrumental en curso, con su avance 0–1; `null` si suena una línea. */
export function findInstrumentalBreak(
    items: readonly LyricsItem[],
    positionSec: number,
): { item: LyricsBreakItem; progress: number } | null {
    const active = items[findActiveItemIndex(items, positionSec)];
    if (!active || active.kind !== 'break') return null;
    const span = active.endSec - active.startSec;
    const progress = span > 0 ? (positionSec - active.startSec) / span : 1;
    return { item: active, progress: Math.min(1, Math.max(0, progress)) };
}

export type LyricsItemState = 'active' | 'past' | 'upcoming';

export function itemState(itemIndex: number, activeIndex: number, firstActiveIndex = activeIndex): LyricsItemState {
    if (itemIndex >= firstActiveIndex && itemIndex <= activeIndex) return 'active';
    return itemIndex < activeIndex ? 'past' : 'upcoming';
}

/**
 * PL-67: las líneas que empiezan en el mismo instante que la activa (voces a la
 * vez, traducción) están activas con ella. Devuelve la primera del grupo.
 */
export function firstActiveItemIndex(items: readonly LyricsItem[], activeIndex: number): number {
    let first = activeIndex;
    while (first > 0 && items[first - 1].kind === 'line' && items[first - 1].startSec === items[activeIndex].startSec) first--;
    return first;
}

/** Inicio del primer elemento posterior a `itemIndex` que no empieza a la vez. */
export function nextStartSec(items: readonly LyricsItem[], itemIndex: number): number | null {
    const own = items[itemIndex]?.startSec;
    return items.slice(itemIndex + 1).find(item => item.startSec > (own ?? 0))?.startSec ?? null;
}

/** Elementos entre este y el activo; antes de la primera línea cuenta desde el inicio. */
export function itemDistance(itemIndex: number, activeIndex: number): number {
    return Math.abs(itemIndex - (activeIndex < 0 ? -1 : activeIndex));
}

export const LYRIC_MIN_OPACITY = 0.16;

/** Atenuación por distancia a la línea activa: 1 en ella y cada vez menos hasta un suelo legible. */
export function lyricOpacity(distance: number): number {
    if (distance <= 0) return 1;
    return Math.max(LYRIC_MIN_OPACITY, Math.round((1 / (1 + 0.7 * distance)) * 100) / 100);
}

// ---------------------------------------------------------------------------
// Relleno por sílaba o palabra
// ---------------------------------------------------------------------------

export type WordState = 'sung' | 'active' | 'pending';

/** Estado de cada palabra de la línea activa en `positionSec`. */
export function wordState(words: readonly LyricWord[], wordIndex: number, positionSec: number): WordState {
    const active = findActiveWordIndex(words as LyricWord[], positionSec);
    if (active < 0 || wordIndex > active) return 'pending';
    return wordIndex < active ? 'sung' : 'active';
}

/**
 * Relleno 0–100 de una palabra en `positionSec`. Su fin es el que declara la
 * fuente (TTML) o, si no, el inicio de la siguiente; la última de la línea
 * acaba cuando empieza la siguiente línea y, sin ese dato, se pinta entera.
 * Con movimiento reducido no hay barrido: la palabra pasa de 0 a 100.
 */
export function wordFill(
    words: readonly LyricWord[],
    wordIndex: number,
    positionSec: number,
    nextLineStartSec: number | null,
    reducedMotion = false,
    decimals = 0,
): number {
    const word = words[wordIndex];
    if (!word) return 0;
    const end = word.endSec ?? resolveWordEndSec(words as LyricWord[], wordIndex, nextLineStartSec);
    const percent = wordFillPercent(word.startSec, end, positionSec, decimals);
    if (!reducedMotion) return percent;
    return positionSec >= word.startSec ? 100 : 0;
}

// ---------------------------------------------------------------------------
// Interpolación de la posición entre ticks (#823)
// ---------------------------------------------------------------------------

/**
 * Tope de lo que se extrapola desde el último tick. El motor emite la posición
 * unas pocas veces por segundo; si los ticks se paran (buffering, motor
 * ocupado) el relleno no puede seguir corriendo con una posición inventada.
 */
export const MAX_EXTRAPOLATION_SEC = 0.75;

/** Último tick real de posición y el instante local (ms) en que llegó. */
export interface PositionAnchor {
    positionSec: number;
    atMs: number;
}

/**
 * Posición estimada en `nowMs` a partir del último tick. En pausa (o con un
 * reloj que retrocede) es el propio tick: nunca se avanza sin reproducir. Un
 * seek no se trata aquí: al llegar el tick nuevo se re-ancla y la estimación
 * parte de ahí, también hacia atrás. Con `durationSec > 0` no pasa del final.
 */
export function interpolatePosition(
    anchor: PositionAnchor,
    nowMs: number,
    playing: boolean,
    playbackRate = 1,
    durationSec = 0,
): number {
    const { positionSec, atMs } = anchor;
    if (!playing || !Number.isFinite(nowMs) || nowMs <= atMs) return positionSec;
    const rate = Number.isFinite(playbackRate) && playbackRate > 0 ? playbackRate : 1;
    const elapsedSec = Math.min(((nowMs - atMs) / 1000) * rate, MAX_EXTRAPOLATION_SEC);
    const estimated = positionSec + elapsedSec;
    return durationSec > 0 ? Math.min(estimated, Math.max(positionSec, durationSec)) : estimated;
}

// ---------------------------------------------------------------------------
// Desplazamiento
// ---------------------------------------------------------------------------

/** `scrollTop` que deja el elemento centrado verticalmente en el contenedor. */
export function centeredScrollTop(args: {
    scrollTop: number;
    containerTop: number;
    containerHeight: number;
    elementTop: number;
    elementHeight: number;
}): number {
    const offset = args.elementTop - args.containerTop;
    return Math.max(0, args.scrollTop + offset - args.containerHeight / 2 + args.elementHeight / 2);
}

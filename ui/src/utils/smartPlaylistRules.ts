/**
 * Contrato de edición de smart playlists v2 (#430).
 *
 * El backend (#429) acepta v1 (array de reglas o `{rules}`) y v2 versionado.
 * Aquí todo se normaliza a un documento v2 con `match` siempre presente: una
 * v1 se abre como AND plano y, al guardar, se reescribe versionada. No hay
 * migración de esquema; el JSON es el único contrato.
 */

import type {
    SmartPlaylistField,
    SmartPlaylistMatch,
    SmartPlaylistOperator,
    SmartPlaylistRule,
    SmartPlaylistRuleGroup,
    SmartPlaylistRuleNode,
    SmartPlaylistRulesDocument,
    SmartPlaylistSort,
    SmartPlaylistSortDirection,
    SmartPlaylistSortField,
} from '@/api/types';

export const SMART_PLAYLIST_MIN_LIMIT = 1;
export const SMART_PLAYLIST_MAX_LIMIT = 10_000;
export const SMART_PLAYLIST_PREVIEW_PAGE_SIZE = 20;
/** P-21: el lector descarta grupos más hondos; el editor no los crea. */
export const SMART_PLAYLIST_MAX_GROUP_DEPTH = 8;

export type SmartFieldInput = 'text' | 'number' | 'boolean' | 'date' | 'datetime';

export interface SmartFieldOption {
    value: SmartPlaylistField;
    label: string;
    operators: SmartPlaylistOperator[];
    input: SmartFieldInput;
    /** P-19: el backend compara tokens exactos; se eligen de una lista. */
    choices?: readonly { value: string; label: string }[];
}

const TEXT_OPERATORS: SmartPlaylistOperator[] = ['contains', 'is', 'isNot'];
const ORDERED_OPERATORS: SmartPlaylistOperator[] = [
    'is',
    'isNot',
    'greaterThan',
    'greaterThanOrEqual',
    'lessThan',
    'lessThanOrEqual',
];
const BOOLEAN_OPERATORS: SmartPlaylistOperator[] = ['is', 'isNot'];

/** Etiquetas y operadores válidos por campo (espejo de la lista blanca Rust). */
export const SMART_FIELD_OPTIONS: readonly SmartFieldOption[] = [
    { value: 'genre', label: 'Genre', operators: TEXT_OPERATORS, input: 'text' },
    {
        value: 'quality', label: 'Audio quality', operators: TEXT_OPERATORS, input: 'text',
        choices: [
            { value: 'hires', label: 'Hi-Res' },
            { value: 'lossless', label: 'Lossless' },
            { value: 'lossy', label: 'Lossy' },
        ],
    },
    { value: 'artist', label: 'Artist', operators: TEXT_OPERATORS, input: 'text' },
    { value: 'album', label: 'Album', operators: TEXT_OPERATORS, input: 'text' },
    { value: 'title', label: 'Title', operators: TEXT_OPERATORS, input: 'text' },
    {
        value: 'service', label: 'Service', operators: TEXT_OPERATORS, input: 'text',
        choices: [
            { value: 'qobuz', label: 'Qobuz' },
            { value: 'tidal', label: 'Tidal' },
            { value: 'spotify', label: 'Spotify' },
            { value: 'deezer', label: 'Deezer' },
            { value: 'soundcloud', label: 'SoundCloud' },
            { value: 'apple_music', label: 'Apple Music' },
        ],
    },
    { value: 'year', label: 'Release year', operators: ORDERED_OPERATORS, input: 'number' },
    { value: 'duration', label: 'Duration (seconds)', operators: ORDERED_OPERATORS, input: 'number' },
    { value: 'playCount', label: 'Play count', operators: ORDERED_OPERATORS, input: 'number' },
    { value: 'addedDate', label: 'Date added', operators: ORDERED_OPERATORS, input: 'date' },
    { value: 'lastPlayed', label: 'Last played', operators: ORDERED_OPERATORS, input: 'datetime' },
    { value: 'hasLyrics', label: 'Has lyrics', operators: BOOLEAN_OPERATORS, input: 'boolean' },
    { value: 'favorite', label: 'Favorite', operators: BOOLEAN_OPERATORS, input: 'boolean' },
    { value: 'downloaded', label: 'Downloaded', operators: BOOLEAN_OPERATORS, input: 'boolean' },
];

export const SMART_SORT_OPTIONS: readonly { value: SmartPlaylistSortField; label: string }[] = [
    { value: 'title', label: 'Title' },
    { value: 'artist', label: 'Artist' },
    { value: 'album', label: 'Album' },
    { value: 'genre', label: 'Genre' },
    { value: 'year', label: 'Release year' },
    { value: 'duration', label: 'Duration' },
    { value: 'quality', label: 'Audio quality' },
    { value: 'addedDate', label: 'Date added' },
    { value: 'playCount', label: 'Play count' },
    { value: 'lastPlayed', label: 'Last played' },
    { value: 'favorite', label: 'Favorite' },
    { value: 'downloaded', label: 'Downloaded' },
];

export const SMART_OPERATOR_LABELS: Readonly<Record<SmartPlaylistOperator, string>> = {
    contains: 'contains',
    is: 'is',
    isNot: 'is not',
    greaterThan: 'greater than',
    greaterThanOrEqual: 'greater than or equal',
    lessThan: 'less than',
    lessThanOrEqual: 'less than or equal',
};

/** Token sin separadores ni mayúsculas, como el normalizador Rust. */
function normalizeToken(raw: string): string {
    return raw.replace(/[_\s-]+/g, '').toLowerCase();
}

const FIELD_BY_TOKEN: Readonly<Record<string, SmartPlaylistField>> = {
    genre: 'genre',
    quality: 'quality',
    audioquality: 'quality',
    artist: 'artist',
    album: 'album',
    year: 'year',
    releaseyear: 'year',
    service: 'service',
    haslyrics: 'hasLyrics',
    addeddate: 'addedDate',
    dateadded: 'addedDate',
    title: 'title',
    duration: 'duration',
    durationms: 'duration',
    playcount: 'playCount',
    plays: 'playCount',
    lastplayed: 'lastPlayed',
    lastplay: 'lastPlayed',
    favorite: 'favorite',
    favourite: 'favorite',
    isfavorite: 'favorite',
    downloaded: 'downloaded',
    isdownloaded: 'downloaded',
    downloadstatus: 'downloaded',
};

const OPERATOR_BY_TOKEN: Readonly<Record<string, SmartPlaylistOperator>> = {
    contains: 'contains',
    like: 'contains',
    is: 'is',
    eq: 'is',
    equals: 'is',
    '=': 'is',
    '==': 'is',
    isnot: 'isNot',
    neq: 'isNot',
    notequals: 'isNot',
    '!=': 'isNot',
    greaterthan: 'greaterThan',
    gt: 'greaterThan',
    '>': 'greaterThan',
    greaterthanorequal: 'greaterThanOrEqual',
    greaterthanorequals: 'greaterThanOrEqual',
    gte: 'greaterThanOrEqual',
    '>=': 'greaterThanOrEqual',
    lessthan: 'lessThan',
    lt: 'lessThan',
    '<': 'lessThan',
    lessthanorequal: 'lessThanOrEqual',
    lessthanorequals: 'lessThanOrEqual',
    lte: 'lessThanOrEqual',
    '<=': 'lessThanOrEqual',
};

const SORT_FIELD_BY_TOKEN: Readonly<Record<string, SmartPlaylistSortField>> = {
    title: 'title',
    artist: 'artist',
    album: 'album',
    genre: 'genre',
    year: 'year',
    releaseyear: 'year',
    duration: 'duration',
    durationms: 'duration',
    quality: 'quality',
    audioquality: 'quality',
    addeddate: 'addedDate',
    dateadded: 'addedDate',
    playcount: 'playCount',
    plays: 'playCount',
    lastplayed: 'lastPlayed',
    lastplay: 'lastPlayed',
    favorite: 'favorite',
    favourite: 'favorite',
    isfavorite: 'favorite',
    downloaded: 'downloaded',
    isdownloaded: 'downloaded',
};

export function canonicalSmartField(raw: unknown): SmartPlaylistField | null {
    return typeof raw === 'string' ? (FIELD_BY_TOKEN[normalizeToken(raw)] ?? null) : null;
}

export function canonicalSmartOperator(raw: unknown): SmartPlaylistOperator | null {
    return typeof raw === 'string' ? (OPERATOR_BY_TOKEN[normalizeToken(raw)] ?? null) : null;
}

export function canonicalSmartSortField(raw: unknown): SmartPlaylistSortField | null {
    return typeof raw === 'string' ? (SORT_FIELD_BY_TOKEN[normalizeToken(raw)] ?? null) : null;
}

export function smartFieldOption(field: SmartPlaylistField): SmartFieldOption {
    return SMART_FIELD_OPTIONS.find(option => option.value === field) ?? SMART_FIELD_OPTIONS[0];
}

export function defaultSmartOperator(field: SmartPlaylistField): SmartPlaylistOperator {
    const { input, choices } = smartFieldOption(field);
    return input === 'text' && !choices ? 'contains' : 'is';
}

/** El backend omite en silencio las reglas sin valor. */
export function isCompleteSmartRule(rule: SmartPlaylistRule): boolean {
    return smartFieldOption(rule.field).input === 'boolean' || rule.value.trim() !== '';
}

export function hasSmartCondition(nodes: readonly SmartPlaylistRuleNode[]): boolean {
    return nodes.some(node => ('rules' in node ? hasSmartCondition(node.rules) : isCompleteSmartRule(node)));
}

export function createSmartRule(field: SmartPlaylistField = 'genre'): SmartPlaylistRule {
    const option = smartFieldOption(field);
    return {
        field: option.value,
        operator: defaultSmartOperator(option.value),
        value: option.input === 'boolean' ? 'true' : '',
    };
}

export function createSmartGroup(match: SmartPlaylistMatch = 'all'): SmartPlaylistRuleGroup {
    return { match, rules: [] };
}

export function emptySmartPlaylistRules(): SmartPlaylistRulesDocument {
    return { version: 2, match: 'all', rules: [], sort: null, limit: null };
}

function parseMatch(raw: unknown): SmartPlaylistMatch {
    if (typeof raw !== 'string') return 'all';
    const token = normalizeToken(raw);
    return token === 'any' || token === 'or' ? 'any' : 'all';
}

function valueToString(raw: unknown): string {
    if (typeof raw === 'string') return raw;
    if (typeof raw === 'number' || typeof raw === 'boolean') return String(raw);
    return '';
}

function parseRuleNode(raw: unknown, depth: number): SmartPlaylistRuleNode | null {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
    const record = raw as Record<string, unknown>;

    // Un objeto con `rules` es un grupo; el resto, una regla hoja.
    if (Array.isArray(record.rules)) {
        if (depth >= SMART_PLAYLIST_MAX_GROUP_DEPTH) return null;
        const rules: SmartPlaylistRuleNode[] = [];
        for (const child of record.rules) {
            const parsed = parseRuleNode(child, depth + 1);
            if (parsed) rules.push(parsed);
        }
        return { match: parseMatch(record.match), rules };
    }

    const field = canonicalSmartField(record.field);
    if (!field) return null;
    const operator = canonicalSmartOperator(record.operator) ?? defaultSmartOperator(field);
    return { field, operator, value: valueToString(record.value) };
}

function parseSort(raw: unknown): SmartPlaylistSort | null {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
    const record = raw as Record<string, unknown>;
    const field = canonicalSmartSortField(record.field);
    if (!field) return null;
    return {
        field,
        direction: normalizeToken(String(record.direction ?? 'asc')) === 'desc' ? 'desc' : 'asc',
    };
}

export function clampSmartPlaylistLimit(raw: unknown): number | null {
    const parsed = typeof raw === 'number' ? raw : Number.parseInt(String(raw ?? ''), 10);
    if (!Number.isFinite(parsed)) return null;
    return Math.min(SMART_PLAYLIST_MAX_LIMIT, Math.max(SMART_PLAYLIST_MIN_LIMIT, Math.trunc(parsed)));
}

export function parseSmartPlaylistLimit(raw: unknown): number | null {
    if (typeof raw !== 'number' || !Number.isSafeInteger(raw)) return null;
    if (raw < SMART_PLAYLIST_MIN_LIMIT || raw > SMART_PLAYLIST_MAX_LIMIT) return null;
    return raw;
}

/**
 * Abre el `rules_json` persistido y lo devuelve como documento v2 editable.
 * Acepta el array v1, el payload `{rules}` y el objeto versionado. Un JSON
 * inesperado se degrada a un documento vacío en vez de romper la vista.
 */
export function parseSmartPlaylistRules(raw: string | null | undefined): SmartPlaylistRulesDocument {
    if (typeof raw !== 'string' || !raw.trim()) {
        return emptySmartPlaylistRules();
    }

    let value: unknown;
    try {
        value = JSON.parse(raw);
    } catch {
        return emptySmartPlaylistRules();
    }

    const document = emptySmartPlaylistRules();
    if (Array.isArray(value)) {
        document.rules = value
            .map(node => parseRuleNode(node, 0))
            .filter((node): node is SmartPlaylistRuleNode => node !== null);
        return document;
    }
    if (!value || typeof value !== 'object') return document;

    const record = value as Record<string, unknown>;
    document.match = parseMatch(record.match);
    if (Array.isArray(record.rules)) {
        document.rules = record.rules
            .map(node => parseRuleNode(node, 0))
            .filter((node): node is SmartPlaylistRuleNode => node !== null);
    }
    document.sort = parseSort(record.sort);
    document.limit = parseSmartPlaylistLimit(record.limit);
    return document;
}

function serializeRuleNode(node: SmartPlaylistRuleNode): Record<string, unknown> {
    if ('rules' in node) {
        return {
            match: node.match,
            rules: node.rules.map(serializeRuleNode),
        };
    }
    return {
        field: node.field,
        operator: node.operator,
        value: node.value,
    };
}

/**
 * Serializa siempre como v2. Es el único JSON que se manda al preview y al
 * guardado, de modo que ambos evalúan exactamente el mismo documento.
 */
export function serializeSmartPlaylistRules(document: SmartPlaylistRulesDocument): string {
    const payload: Record<string, unknown> = {
        version: 2,
        match: document.match,
        rules: document.rules.map(serializeRuleNode),
    };
    if (document.sort) payload.sort = document.sort;
    if (document.limit !== null && document.limit !== undefined) payload.limit = document.limit;
    return JSON.stringify(payload);
}

/** Número de reglas hoja y de grupos, para resúmenes de la UI. */
export function countSmartRules(nodes: readonly SmartPlaylistRuleNode[]): number {
    return nodes.reduce((total, node) => {
        if ('rules' in node) return total + countSmartRules(node.rules);
        return total + 1;
    }, 0);
}

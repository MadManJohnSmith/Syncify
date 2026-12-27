/**
 * Centralized frontend catalog mapping typed Rust IPC error codes to plain,
 * respectful English copy (Simple Design -> Respectful).
 *
 * Raw backend OS errors, file paths, sandbox jargon, and Spanish diagnostics
 * never surface to the user; unrecognized backend strings fall back to
 * `GENERIC_IPC_ERROR_MESSAGE`.
 */

export interface IpcErrorPayload {
    code: string;
    params?: Record<string, string>;
}

export const GENERIC_IPC_ERROR_MESSAGE = 'Something went wrong. Please try again.';

type MessageFormatter = (params?: Record<string, string>) => string;

function param(params: Record<string, string> | undefined, key: string): string | undefined {
    const val = params?.[key];
    return typeof val === 'string' && val.trim().length > 0 ? val.trim() : undefined;
}

export const IPC_ERROR_CATALOG: Record<string, MessageFormatter> = {
    // Lyrics file import & confinement
    LYRICS_PATH_EMPTY: () => 'Select a lyrics file to import.',
    LYRICS_PATH_NOT_ABSOLUTE: () => 'Select a valid lyrics file from your computer.',
    LYRICS_PATH_TRAVERSAL: () => 'That file location cannot be accessed. Choose a lyrics file directly.',
    LYRICS_PATH_PROTECTED: () => 'Files in protected system folders cannot be imported.',
    LYRICS_FILE_NAME_INVALID: () => 'The selected lyrics file name is not valid.',
    LYRICS_HIDDEN_FILE: () => 'Hidden or configuration files cannot be imported as lyrics.',
    LYRICS_EXTENSION_MISSING: () => 'Unsupported lyrics file. Choose a .lrc or .txt file.',
    LYRICS_EXTENSION_UNSUPPORTED: (p) => {
        const ext = param(p, 'ext');
        return ext
            ? `Unsupported lyrics file (.${ext}). Choose a .lrc or .txt file.`
            : 'Unsupported lyrics file. Choose a .lrc or .txt file.';
    },
    LYRICS_FILE_NOT_FOUND: () => 'The selected lyrics file could not be found.',
    LYRICS_FILE_TOO_LARGE: (p) => {
        const maxMb = param(p, 'maxMb') ?? '1';
        return `The lyrics file is too large (maximum ${maxMb} MB).`;
    },
    LYRICS_PATH_OUTSIDE_ALLOWED: () => 'That file cannot be opened from its current folder. Choose a lyrics file using the file picker.',
    LYRICS_READ_FAILED: () => 'Could not read the lyrics file. Check that it is accessible and try again.',
    LYRICS_FILE_EMPTY: () => 'The lyrics file is empty. Choose a file that contains lyrics text.',

    // Playlist file import & lookup
    PLAYLIST_EXTENSION_MISSING: () => 'This file has no extension. Use a .m3u, .m3u8, .csv, or .txt playlist file.',
    PLAYLIST_FORMAT_UNSUPPORTED: (p) => {
        const ext = param(p, 'ext');
        return ext
            ? `Unsupported playlist format (.${ext}). Use a .m3u, .m3u8, .csv, or .txt file.`
            : 'Unsupported playlist format. Use a .m3u, .m3u8, .csv, or .txt file.';
    },
    PLAYLIST_FILE_EMPTY: () => 'No tracks were found in this playlist file. Check the file contents and try again.',
    PLAYLIST_ACCOUNT_REQUIRED: () => 'Connect at least one music service in Accounts before importing a playlist.',
    PLAYLIST_NOT_FOUND: () => 'That playlist could not be found.',
    PLAYLIST_DELETED: () => 'That playlist has been deleted.',

    // Local sidecar opening
    SIDECAR_PATH_EMPTY: () => 'There is no file to open.',
    SIDECAR_PATH_UNC: () => 'Network and device paths cannot be opened.',
    SIDECAR_PATH_NOT_ABSOLUTE: () => 'The file path must be an absolute path.',
    SIDECAR_PATH_TRAVERSAL: () => 'That file location cannot be accessed.',
    SIDECAR_PATH_PROTECTED: () => 'Files in protected system folders cannot be opened.',
    SIDECAR_FILE_NAME_INVALID: () => 'The file name is not valid.',
    SIDECAR_HIDDEN_FILE: () => 'Hidden files cannot be opened.',
    SIDECAR_PATH_OUTSIDE_ALLOWED: () => 'That file is outside your allowed library folders and cannot be opened.',
    SIDECAR_FILE_NOT_FOUND: () => 'The file could not be found on disk.',
    SIDECAR_EXTENSION_UNSUPPORTED: (p) => {
        const ext = param(p, 'ext');
        return ext
            ? `Files of type .${ext} cannot be opened externally.`
            : 'This file type cannot be opened externally.';
    },
    SIDECAR_OPEN_FAILED: () => 'Could not open the file with your default application.',

    // Batch library actions & metadata validation
    METADATA_FIELD_DUPLICATE_ALIAS: (p) => {
        const field = param(p, 'field');
        return field
            ? `The field "${field}" was provided more than once.`
            : 'A metadata field was provided more than once.';
    },
    METADATA_FIELD_UNKNOWN: (p) => {
        const field = param(p, 'field');
        return field
            ? `"${field}" is not a supported batch metadata field.`
            : 'One of the selected metadata fields is not supported for batch editing.';
    },
    METADATA_FIELD_INVALID_TEXT: (p) => {
        const field = param(p, 'field');
        return field ? `The "${field}" field must be text.` : 'This metadata field must be text.';
    },
    METADATA_FIELD_EMPTY: (p) => {
        const field = param(p, 'field');
        return field ? `The "${field}" field cannot be empty.` : 'This metadata field cannot be empty.';
    },
    METADATA_FIELD_INVALID_YEAR: (p) => {
        const field = param(p, 'field');
        return field ? `The "${field}" field must be a 4-digit year.` : 'Enter a valid 4-digit year.';
    },
    METADATA_FIELD_YEAR_OUT_OF_RANGE: () => 'The year must be between 1000 and 9999.',
    METADATA_FIELD_INVALID_INTEGER: (p) => {
        const field = param(p, 'field');
        return field ? `The "${field}" field must be a whole number.` : 'Enter a whole number.';
    },
    METADATA_FIELD_OUT_OF_RANGE: (p) => {
        const field = param(p, 'field');
        return field ? `The value for "${field}" is out of range.` : 'The entered value is out of range.';
    },
    METADATA_FIELD_INVALID_BOOLEAN: (p) => {
        const field = param(p, 'field');
        return field ? `The "${field}" field must be true or false.` : 'This field must be true or false.';
    },
    METADATA_TRACK_NOT_FOUND: () => 'This track is no longer in your library.',
    METADATA_UPDATE_FAILED: () => 'Could not save the metadata changes. Please try again.',
    LIBRARY_ACTION_PER_TRACK_ONLY: () => 'This action must be confirmed one track at a time.',
    LIBRARY_ACTION_FAILED: () => 'Could not complete the library action. Please try again.',

    // Playback queue
    QUEUE_INVALID_PROVIDER: () => 'The selected music service is not valid.',
    QUEUE_MISSING_PROVIDER_TRACK: () => 'This track is missing its provider identifier.',
    QUEUE_PROVIDER_NOT_FOUND: () => 'The music service for this track could not be found.',
    QUEUE_PROVIDER_STREAMING_UNSUPPORTED: (p) => {
        const provider = param(p, 'provider');
        return provider
            ? `${provider} does not support direct streaming in the play queue.`
            : 'This service does not support direct streaming in the play queue.';
    },
    QUEUE_ENTRY_NOT_IN_HISTORY: () => 'That track is no longer in your playback history.',
    QUEUE_ENTRY_NOT_PENDING: () => 'That track is no longer in the upcoming queue.',
    QUEUE_REORDER_MISMATCH: () => 'The queue changed while reordering. Please try again.',
    QUEUE_REORDER_EMPTY: () => 'There are no tracks to reorder.',
    QUEUE_ENTRY_NOT_PLAYABLE_STATE: () => 'That queue item is no longer available to play.',
    QUEUE_INVALID_TRACK_ID: () => 'The selected track could not be loaded.',
    QUEUE_INVALID_ENTRY_ID: () => 'The selected queue item is not valid.',
    QUEUE_AMBIGUOUS_CURRENT: () => 'Playback queue state needs a refresh. Please try again.',
    QUEUE_ENTRY_NOT_FOUND: () => 'That queue item no longer exists.',
    QUEUE_INVALID_POSITION: () => 'Playback position is not valid.',
    QUEUE_INVALID_VOLUME: () => 'Volume must be between 0% and 100%.',
    QUEUE_OPERATION_FAILED: () => 'Could not update the play queue. Please try again.',

    // Track tag reading/writing & repair
    TAG_FILE_NOT_DOWNLOADED: () => 'This track has no downloaded audio file on disk.',
    TAG_FLAC_READ_FAILED: () => 'Could not read tags from the FLAC file.',
    TAG_FLAC_WRITE_FAILED: () => 'Could not write tags to the FLAC file.',
    TAG_REPAIR_VERIFICATION_FAILED: (p) => {
        const tag = param(p, 'tag');
        return tag
            ? `Could not verify the repaired "${tag}" tag on disk.`
            : 'Could not verify the repaired tags on disk.';
    },
    TAG_REPAIR_UNSUPPORTED_FORMAT: (p) => {
        const format = param(p, 'format');
        return format
            ? `Country and region tag repair only supports FLAC files (this file is ${format}).`
            : 'Country and region tag repair only supports FLAC files.';
    },
    TAG_PAYLOAD_MISSING: () => 'No tag changes were provided.',
    TAG_READ_FAILED: () => 'Could not read tags from the audio file.',

    // Service sync
    SYNC_AUTH_REQUIRED: (p) => {
        const service = param(p, 'service');
        return service
            ? `${service} requires you to reconnect your account in Accounts.`
            : 'Your account session expired. Reconnect it in Accounts.';
    },

    // Playback resolution
    NO_PLAYABLE_SOURCE: () => 'No playable source is available for this track.',
    NoPlayableSource: () => 'No playable source is available for this track.',
};

function extractStringParams(raw: unknown): Record<string, string> | undefined {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
        return undefined;
    }
    const result: Record<string, string> = {};
    for (const [key, value] of Object.entries(raw as Record<string, unknown>)) {
        if (typeof value === 'string') {
            result[key] = value;
        }
    }
    return Object.keys(result).length > 0 ? result : undefined;
}

/**
 * Parse a structured IPC error payload from either a plain object
 * `{ code, params? }` or a JSON-encoded string `'{"code":"..."}'`.
 */
export function parseIpcErrorPayload(raw: unknown): IpcErrorPayload | null {
    if (!raw) return null;

    if (typeof raw === 'string') {
        const trimmed = raw.trim();
        if (!trimmed.startsWith('{') || !trimmed.endsWith('}')) {
            return null;
        }
        try {
            const parsed = JSON.parse(trimmed) as unknown;
            return parseIpcErrorPayload(parsed);
        } catch {
            return null;
        }
    }

    if (typeof raw === 'object' && !Array.isArray(raw)) {
        const obj = raw as Record<string, unknown>;
        if (typeof obj.code === 'string' && obj.code.trim().length > 0) {
            return {
                code: obj.code.trim(),
                params: extractStringParams(obj.params),
            };
        }
    }

    return null;
}

/**
 * Resolve a known IPC error code to plain English copy, or `null` if unknown.
 */
export function resolveIpcErrorMessage(
    code: string,
    params?: Record<string, string>,
): string | null {
    const formatter = IPC_ERROR_CATALOG[code];
    return formatter ? formatter(params) : null;
}

/**
 * Detect legacy string error codes (e.g. `NoPlayableSource: ...`) that have not
 * yet been migrated to JSON payloads.
 */
export function extractLegacyErrorCode(raw: string): string | null {
    if (raw.includes('NoPlayableSource')) {
        return 'NO_PLAYABLE_SOURCE';
    }
    return null;
}

const SPANISH_ERROR_PATTERN =
    /[áéíóúüñ¿¡]|\b(?:acceso denegado|no se pudo|no se encontraron|no existe|archivo sin|formato de|la entrada|la playlist|el archivo|el servicio|el campo|debe ser|estado ambiguo|vuelve a ejecutar)\b/i;

const INTERNAL_JARGON_OR_PATH_PATTERN =
    /sandbox violation|\bos error \d+\b|(?:^|[\s:(])(?:\/(?:home|Users|etc|proc|sys|var|dev)\/|[A-Za-z]:\\Users\\)/i;

/**
 * Returns true if a raw unmigrated backend error string contains Spanish copy,
 * sandbox jargon, OS/path internals, or unparsed JSON and must be replaced with
 * a safe generic English fallback.
 */
export function isUnsafeRawBackendMessage(raw: string): boolean {
    const trimmed = raw.trim();
    if (trimmed.length === 0) return true;
    if ((trimmed.startsWith('{') && trimmed.endsWith('}')) || (trimmed.startsWith('[') && trimmed.endsWith(']'))) {
        return true;
    }
    if (SPANISH_ERROR_PATTERN.test(trimmed)) return true;
    if (INTERNAL_JARGON_OR_PATH_PATTERN.test(trimmed)) return true;
    return false;
}

/**
 * Convert any caught error into a safe, user-facing English message from the
 * catalog, falling back to `fallback` or `GENERIC_IPC_ERROR_MESSAGE`.
 */
export function formatUserError(
    error: unknown,
    fallback: string = GENERIC_IPC_ERROR_MESSAGE,
): string {
    if (error && typeof error === 'object') {
        const candidate = error as {
            name?: unknown;
            code?: unknown;
            params?: unknown;
            message?: unknown;
        };

        if (typeof candidate.code === 'string') {
            const mapped = resolveIpcErrorMessage(
                candidate.code,
                extractStringParams(candidate.params),
            );
            if (mapped) return mapped;
            return fallback;
        }

        const directPayload = parseIpcErrorPayload(error);
        if (directPayload) {
            const mapped = resolveIpcErrorMessage(directPayload.code, directPayload.params);
            return mapped ?? fallback;
        }

        if (typeof candidate.message === 'string') {
            const msgPayload = parseIpcErrorPayload(candidate.message);
            if (msgPayload) {
                const mapped = resolveIpcErrorMessage(msgPayload.code, msgPayload.params);
                return mapped ?? fallback;
            }
            const legacy = extractLegacyErrorCode(candidate.message);
            if (legacy) {
                const mapped = resolveIpcErrorMessage(legacy);
                if (mapped) return mapped;
            }
            if (!isUnsafeRawBackendMessage(candidate.message)) {
                return candidate.message.trim();
            }
        }
    }

    if (typeof error === 'string') {
        const payload = parseIpcErrorPayload(error);
        if (payload) {
            const mapped = resolveIpcErrorMessage(payload.code, payload.params);
            return mapped ?? fallback;
        }
        const legacy = extractLegacyErrorCode(error);
        if (legacy) {
            const mapped = resolveIpcErrorMessage(legacy);
            if (mapped) return mapped;
        }
        if (!isUnsafeRawBackendMessage(error)) {
            return error.trim();
        }
    }

    return fallback;
}

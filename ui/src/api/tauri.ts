/**
 * Tauri API Base Helper
 * 
 * Provides typed invoke wrapper with error handling for Tauri commands.
 */

import { invoke } from '@tauri-apps/api/core';
import {
    GENERIC_IPC_ERROR_MESSAGE,
    extractLegacyErrorCode,
    isUnsafeRawBackendMessage,
    parseIpcErrorPayload,
    resolveIpcErrorMessage,
} from './errorCatalog';

/**
 * Custom error class for Tauri command failures
 */
export class TauriError extends Error {
    constructor(
        message: string,
        public command?: string,
        public details?: unknown,
        public code?: string,
        public params?: Record<string, string>
    ) {
        super(message);
        this.name = 'TauriError';
    }
}

/**
 * Sensitive key pattern to detect secrets, tokens, passwords, and cryptographic keys.
 * Matches case-insensitively: password, secret, client_secret, credentials,
 * credentials_json, token, access_token, refresh_token, api_key, crypto_key, private_key, auth.
 */
const SENSITIVE_KEY_REGEX = /(?:password|passwd|pwd|secret|client[_-]?secret|credentials?(?:[_-]?json)?|tokens?|access[_-]?token|refresh[_-]?token|api[_-]?key|apikey|crypto[_-]?key|private[_-]?key|^auth$|[_-]auth$|[_-]auth[_-]|authorization)/i;

/**
 * Suffixes that indicate status/state flags rather than sensitive secret values.
 * e.g., credentials_invalid: false, credentials_valid: true, credentials_expired: false.
 */
const NON_SENSITIVE_KEY_SUFFIX_REGEX = /(?:_valid|_invalid|_expired|_status|_count|_type)$/i;

/**
 * Check if an object key represents a sensitive field that must be redacted.
 */
export function isSensitiveKey(key: string): boolean {
    if (!key || typeof key !== 'string') return false;

    // Convert camelCase to snake_case for uniform evaluation
    const normalized = key.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase().trim();

    // Whitelist status/boolean/counter flags that contain credential/token/auth substrings
    // but only carry non-sensitive metadata (e.g. credentials_invalid, requires_auth, is_authenticated)
    if (NON_SENSITIVE_KEY_SUFFIX_REGEX.test(normalized) || /^(?:requires?_|is_)/i.test(normalized)) {
        return false;
    }

    return SENSITIVE_KEY_REGEX.test(normalized);
}

/**
 * Redact sensitive patterns inside free-form text strings (e.g. Bearer tokens, URLs with passwords, JWTs).
 */
export function sanitizeSensitiveString(str: string): string {
    if (!str || typeof str !== 'string') return str;

    return str
        .replace(/\b(bearer\s+)[a-zA-Z0-9_\-.=]+/gi, '$1[REDACTED]')
        .replace(/\b(basic\s+)[a-zA-Z0-9+/=]{8,}/gi, '$1[REDACTED]')
        .replace(/\b(cookie\s*:\s*)[^\r\n]+/gi, '$1[REDACTED]')
        .replace(/\b((?:token|access_token|refresh_token|api[_-]?key|apikey|secret|client[_-]?secret|password|passwd|pwd|auth_token)\s*[:=]\s*)(['"]?)([^'"\s,;&]+)(\2)/gi, '$1$2[REDACTED]$4')
        .replace(/(https?:\/\/)([^:\s]+):([^@\s]+)@/gi, '$1$2:[REDACTED]@')
        .replace(/\beyJ[a-zA-Z0-9_-]{10,}\.eyJ[a-zA-Z0-9_-]{10,}\.[a-zA-Z0-9_\-=]+/g, '[REDACTED]');
}

/**
 * Recursively sanitizes any payload (objects, arrays, strings, JSON strings)
 * to mask sensitive keys and credentials before logging to console or DevTools.
 *
 * Does not mutate the input argument.
 */
export function sanitizeSensitivePayload(data: unknown, visited = new WeakSet()): unknown {
    if (data === null || data === undefined) {
        return data;
    }

    if (typeof data === 'string') {
        const trimmed = data.trim();
        if ((trimmed.startsWith('{') && trimmed.endsWith('}')) || (trimmed.startsWith('[') && trimmed.endsWith(']'))) {
            try {
                const parsed = JSON.parse(trimmed);
                if (parsed !== null && typeof parsed === 'object') {
                    const sanitized = sanitizeSensitivePayload(parsed, visited);
                    return JSON.stringify(sanitized);
                }
            } catch {
                // Not valid JSON; fall through to string redaction
            }
        }
        return sanitizeSensitiveString(data);
    }

    if (typeof data !== 'object') {
        return data;
    }

    // Guard against circular references
    if (visited.has(data)) {
        return '[CIRCULAR]';
    }
    visited.add(data);

    if (Array.isArray(data)) {
        return data.map(item => sanitizeSensitivePayload(item, visited));
    }

    // Special objects (Date, RegExp, Error)
    if (data instanceof Date || data instanceof RegExp) {
        return data;
    }

    if (data instanceof Error) {
        return {
            name: data.name,
            message: sanitizeSensitiveString(data.message),
            stack: data.stack ? sanitizeSensitiveString(data.stack) : undefined,
        };
    }

    const sanitizedObj: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(data as Record<string, unknown>)) {
        if (isSensitiveKey(key)) {
            sanitizedObj[key] = '[REDACTED]';
        } else {
            sanitizedObj[key] = sanitizeSensitivePayload(value, visited);
        }
    }

    return sanitizedObj;
}

/**
 * Invoke a Tauri command with type safety and error handling
 */
export async function invokeCommand<T>(
    command: string,
    args?: Record<string, unknown>
): Promise<T> {
    const suppressDebugLogs = import.meta.env.PROD === true || import.meta.env.MODE === 'test';
    try {
        if (!suppressDebugLogs) {
            console.debug(`[Tauri] Invoking: ${command}`, sanitizeSensitivePayload(args));
        }
        // Commands without arguments are invoked with a single argument so the
        // IPC signature matches the backend command exactly.
        const result = args === undefined
            ? await invoke<T>(command)
            : await invoke<T>(command, args);
        if (!suppressDebugLogs) {
            console.debug(`[Tauri] ${command} success:`, sanitizeSensitivePayload(result));
        }
        return result;
    } catch (error) {
        console.error(`[Tauri] Command "${command}" failed:`, sanitizeSensitivePayload(error));

        if (error instanceof TauriError) {
            throw error;
        }

        // Parse structured IPC error payload (either JSON object or JSON string)
        const structured = parseIpcErrorPayload(error);
        if (structured) {
            const safeParams = structured.params
                ? (sanitizeSensitivePayload(structured.params) as Record<string, string>)
                : undefined;
            const message =
                resolveIpcErrorMessage(structured.code, safeParams) ?? GENERIC_IPC_ERROR_MESSAGE;
            throw new TauriError(message, command, undefined, structured.code, safeParams);
        }

        // Handle raw Rust string responses
        if (typeof error === 'string') {
            const legacyCode = extractLegacyErrorCode(error);
            if (legacyCode) {
                const message = resolveIpcErrorMessage(legacyCode) ?? GENERIC_IPC_ERROR_MESSAGE;
                throw new TauriError(message, command, undefined, legacyCode);
            }
            const safeMessage = isUnsafeRawBackendMessage(error)
                ? GENERIC_IPC_ERROR_MESSAGE
                : sanitizeSensitiveString(error);
            throw new TauriError(safeMessage, command);
        }

        // Handle Error instances (e.g. from Tauri runtime or mocks)
        if (error instanceof Error) {
            const nestedPayload = parseIpcErrorPayload(error.message);
            if (nestedPayload) {
                const safeParams = nestedPayload.params
                    ? (sanitizeSensitivePayload(nestedPayload.params) as Record<string, string>)
                    : undefined;
                const message =
                    resolveIpcErrorMessage(nestedPayload.code, safeParams) ??
                    GENERIC_IPC_ERROR_MESSAGE;
                throw new TauriError(message, command, undefined, nestedPayload.code, safeParams);
            }
            const legacyCode = extractLegacyErrorCode(error.message);
            if (legacyCode) {
                const message = resolveIpcErrorMessage(legacyCode) ?? GENERIC_IPC_ERROR_MESSAGE;
                throw new TauriError(message, command, undefined, legacyCode);
            }
            const safeMessage = isUnsafeRawBackendMessage(error.message)
                ? GENERIC_IPC_ERROR_MESSAGE
                : sanitizeSensitiveString(error.message);
            throw new TauriError(safeMessage, command, sanitizeSensitivePayload(error));
        }

        throw new TauriError(
            GENERIC_IPC_ERROR_MESSAGE,
            command,
            sanitizeSensitivePayload(error)
        );
    }
}

/**
 * Type-safe command creator factory
 * 
 * @example
 * const getLibrary = createCommand<void, Track[]>('get_library');
 * const tracks = await getLibrary();
 */
export function createCommand<TArgs = void, TResult = void>(
    commandName: string
) {
    return async (args?: TArgs): Promise<TResult> => {
        return invokeCommand<TResult>(commandName, args as Record<string, unknown>);
    };
}

/**
 * Check if running in Tauri environment
 */
export function isTauri(): boolean {
    return (
        typeof window !== 'undefined' &&
        ('__TAURI_INTERNALS__' in window || '__TAURI__' in window || !!(window as any).isTauri)
    );
}

/**
 * Safe invoke that returns null if not in Tauri environment
 */
export async function safeInvoke<T>(
    command: string,
    args?: Record<string, unknown>
): Promise<T | null> {
    if (!isTauri()) {
        console.warn(`[Tauri] Not in Tauri environment, skipping: ${command}`);
        return null;
    }
    return invokeCommand<T>(command, args);
}

/**
 * Canonical catalog of Tauri IPC event names.
 * Standardizes event names between Frontend listeners and Backend Rust emitters.
 */
export const TauriEvents = {
    // Download events
    DOWNLOAD_PROGRESS: 'syncify:download_progress',
    DOWNLOAD_COMPLETE: 'syncify:download_progress',
    DOWNLOAD_FAILED: 'syncify:download_progress',
    // DownloadJob (D07, spec #111 / issue #119): ciclo y contadores del job.
    DOWNLOAD_JOB_PROGRESS: 'syncify:download_job_progress',

    // Canonical progress channel (scans, organizer, tools, single-track pipeline)
    PROGRESS: 'syncify:progress',

    // Import / Sync events
    IMPORT_PROGRESS: 'import-progress',
    IMPORT_COMPLETE: 'import-complete',
    IMPORT_FAILED: 'import-failed',
    SYNC_PROGRESS: 'sync-progress',
    SYNC_COMPLETE: 'sync-complete',
    SYNC_FAILED: 'sync-failed',
    // SyncRun: corridas con estado del contrato de sincronización (ADR-0006,
    // issue #65). Los emite el job de corridas; la ficha de cuenta los escucha.
    SYNC_RUN_STARTED: 'sync-run-started',
    SYNC_RUN_PROGRESS: 'sync-run-progress',
    SYNC_RUN_FINISHED: 'sync-run-finished',
    SYNC_RUN_ERROR: 'sync-run-error',
    MB_DUMP_PROGRESS: 'mb-dump-progress',

    // Auth events
    AUTH_STATE_UPDATED: 'auth-state-updated',
    /** Ciclo de vida de cuenta cambió (issue #85): enabled|disabled|archived. */
    ACCOUNT_STATE_CHANGED: 'account-state-changed',
    AUTH_SESSION_EXPIRED: 'auth-session-expired',
    SYNC_SETTINGS_UPDATED: 'sync-settings-updated',

    // In-app login per account (issue #84): the webview window reports the
    // attempt lifecycle; the credentials themselves arrive via auth-state-updated.
    ACCOUNT_LOGIN_STARTED: 'account-login-started',
    ACCOUNT_LOGIN_COMPLETED: 'account-login-completed',
    ACCOUNT_LOGIN_FAILED: 'account-login-failed',
    ACCOUNT_LOGIN_CANCELLED: 'account-login-cancelled',
    /** #765: la ventana de login de Tidal no avanzó en 60 s; ofrecer el navegador del sistema. */
    ACCOUNT_LOGIN_FALLBACK: 'account-login-fallback',

    // Enrichment events.
    ENRICHMENT_PROGRESS: 'enrichment-progress',
    ENRICHMENT_STATUS: 'background-enrichment-status',
    BACKGROUND_ENRICHMENT_STATUS: 'background-enrichment-status',
    ENRICHMENT_EVENT: 'syncify:enrichment_event',

    // Library events
    LIBRARY_UPDATED: 'library-updated',
    // L05 (#102): avance por bloque y resumen agregado de acciones por lotes.
    LIBRARY_ACTION_PROGRESS: 'library-action-progress',
    LIBRARY_ACTION_FINISHED: 'library-action-finished',

    // Lyrics & Artwork events
    LYRICS_FETCH_PROGRESS: 'lyrics-fetch-progress',
    LYRICS_SWEEP_PROGRESS: 'lyrics-sweep-progress',
    KARAOKE_REFETCH_PROGRESS: 'karaoke-refetch-progress',
    /** #885: progreso de los barridos de letras y portadas. */
    LIBRARY_SWEEP_PROGRESS: 'library-sweep-progress',
    ANIMATED_COVER_SWEEP_PROGRESS: 'animated-cover-sweep-progress',

    // Migration & System events
    MIGRATION_PROGRESS: 'migration-progress',
    MIGRATION_PREVIEW_PROGRESS: 'migration-preview-progress',
    /** #885: progreso por elemento al planear o aplicar reparaciones de desambiguación. */
    DISAMBIGUATION_REPAIR_PROGRESS: 'disambiguation-repair-progress',
    /** Progress per track while applying a confirmed Tidal metadata & path repair plan. */
    TIDAL_REPAIR_PROGRESS: 'tidal-repair-progress',
    /** #888: pistas buscadas al preparar el envío de una playlist. */
    PLAYLIST_SEND_PROGRESS: 'playlist-send-progress',
    NOTIFICATION: 'syncify:notification',
    SERVICE_NOTIFICATION: 'service-notification',
    LOG_EVENT: 'syncify:log_event',
    TRAY_NOTIFICATION: 'tray-notification',
    TRAY_SETTINGS_CHANGED: 'tray-settings-changed',
    TRAY_OPEN_SETTINGS: 'tray-open-settings',
    PYTHON_DEPS_MISSING: 'python_deps_missing',
    BPM_ANALYSIS_PROGRESS: 'syncify:bpm_analysis_progress',
    FAVORITES_SYNC_COMPLETED: 'syncify:favorites_sync_completed',
    WORKER_FATAL: 'worker_fatal',
    WORKER_RESTARTED: 'worker_restarted',

    // Playback events (motor nativo, fase 1)
    PLAYER_TICK: 'player:tick',
    PLAYER_ENDED: 'player:ended',
    // Fase 2: estado de la caché de streaming (buffer, calidad obtenida)
    PLAYER_STREAM_STATE: 'player:stream-state',
    // P01 (#132): el backend decidió la siguiente pista tras el fin natural
    PLAYER_ADVANCED: 'player:advanced',
    // #492: el avance automático falló y la reproducción quedó parada
    PLAYER_ADVANCE_FAILED: 'player:advance-failed',
    // #799: la pista terminó y la cola no tiene nada más que reproducir
    PLAYER_QUEUE_ENDED: 'player:queue-ended',
    // P02 (#133): modos persistidos por el backend (MPRIS reordena la cola)
    PLAYER_MODES_CHANGED: 'player:modes-changed',
    // P03 (#134): una entrada efímera cambió de identidad o de promoción
    PLAYER_QUEUE_ENTRY_CHANGED: 'player:queue-entry-changed',
    // P05 (#136): estado honesto del prefetch gapless (queued/unavailable/failed)
    PLAYER_PREFETCH_STATE: 'player:prefetch-state',
} as const;

export type TauriEventName = typeof TauriEvents[keyof typeof TauriEvents];


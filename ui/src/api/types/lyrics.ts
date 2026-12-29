// Barrel split from api/types.ts; tipos espejo de los comandos Rust.
// ==============================================
// LYRICS TYPES
// ==============================================

export interface LyricsData {
    synced_lyrics: string | null;
    plain_lyrics: string | null;
    word_synced: boolean;
    instrumental: boolean | null;
    source: string | null;
}

export interface LyricsResult {
    success: boolean;
    data: LyricsData | null;
    error: string | null;
}

export interface LyricsStats {
    total_tracks: number;
    with_lyrics: number;
    synced_lyrics: number;
    embedded_lyrics: number;
}

// ==============================================
// LYRICS TYPES
// ==============================================

export interface Lyrics {
    id: number;
    track_id: number;
    format: 'ttml' | 'lrc' | 'plain' | 'instrumental';
    sync_level: 'syllable' | 'word' | 'line' | 'none' | null;
    source: string | null;
    content: string;
    language: string | null;
    embedded_in_file: boolean;
    created_at: string;
    /** #852: palabras que siguen tapadas tras descensurar (0 = ninguna). */
    censored_words?: number;
    /** ADR-0030: TTML canónico con cantantes, coros y crédito; `content` sigue siendo LRC. */
    vocal_ttml?: string | null;
}

/**
 * Wire contract of `get_lyrics_versions` / `pin_lyrics_version` /
 * `unpin_lyrics_version` (commands/lyrics.rs). `id` is the frontier id:
 * negative for a row of `lyrics_versions`, positive for a historical `lyrics`
 * row. `active` and `pinned` come from the persisted store, not from the
 * session.
 */
export interface LyricsVersion {
    id: number;
    track_id: number;
    provider_id: string;
    source: string;
    language: string | null;
    format: string;
    sync_level: string;
    embedded_in_file: boolean;
    obtained_at: string | null;
    pinned: boolean;
    pinned_at: string | null;
    active: boolean;
}

/**
 * Wire contract of the Rust `LyricsSearchResult` (commands/lyrics.rs).
 * One entry per provider response returned by `search_lyrics`.
 */
export interface LyricsSearchResult {
    source: string;
    title: string;
    artist: string;
    album: string | null;
    duration_ms: number | null;
    synced_lyrics: string | null;   // LRC payload when the provider has timed lines
    plain_lyrics: string | null;    // Unsynced text fallback
    sync_type: string;              // 'LINE_SYNCED' | 'WORD_SYNCED' | 'NOT_SYNCED'
    instrumental: boolean;
    vocal_ttml?: string | null;     // TTML con cantantes, coros y crédito
}

/**
 * Wire contract of the Rust `BatchLyricsResult` (commands/lyrics.rs).
 * `cancelled` is the terminal state of the run, so a cancelled run is never
 * mistaken for a completed one.
 */
export interface BatchLyricsResult {
    fetched: number;
    failed: number;
    skipped: number;
    cancelled: boolean;
    pruned?: number;
}

/** Running totals of `clean_stored_lyrics` (services/lyrics_cleanup.rs). */
export interface LyricsCleanupTotals {
    checked: number;
    cleaned: number;
    files_updated: number;
    /** Needed cleaning, but the user wrote or pinned them. */
    kept_user: number;
    /** Only credits or notices: cleaning would leave nothing. */
    kept_empty: number;
    failed: number;
}

export interface BatchDeleteTrackError {
    track_id: number;
    error: string;
}

export interface BatchDeleteLyricsResult {
    deleted: number;
    failed: number;
    errors: BatchDeleteTrackError[];
}

export interface BatchExportLyricsResult {
    written: number;
    skipped: number;
    failed: number;
    errors: string[];
}

// ==============================================
// SPRINT 3: LYRICS TAB + SETTINGS
// ==============================================

export interface LyricsProviderSetting {
    id: number;
    provider_id: string;
    provider_name: string;
    enabled: boolean;
    priority: number;
    sync_level: string;
    /** Only the sources that declare a probe in the lyrics engine (Spotify and
     * Musixmatch) can be tested (#564). */
    test_supported: boolean;
}

export interface LyricsConfig {
    id: number;
    min_sync_level: string;
    preferred_language: string;
    storage_format: string;
    auto_fetch_on_import: boolean;
    retry_failed: boolean;
    retry_frequency: string;
    /** Tidal's own lyrics endpoint competes during Tidal downloads (#762). */
    tidal_native_enabled?: boolean;
}

// ==============================================
// LY04b (#419): LYRICS SOURCE CREDENTIALS
// ==============================================

/** Wire contract of `LyricsSourceCredentialStatus` (commands/lyrics.rs). */
export interface LyricsSourceCredentialStatus {
    provider_id: string;
    setting_key: string;
    credential_required: boolean;
    configured: boolean;
    /** `••••ab12` when configured; never the secret itself. */
    masked: string | null;
    source: 'settings' | 'env' | 'none';
}

/** Desenlace tipado de la sonda de LY04a. */
export type LyricsSourceProbeStatus = 'ok' | 'missing_credential' | 'source_unavailable';

/** Wire contract of `LyricsSourceProbe` (syncify-lyrics-engine::probe). */
export interface LyricsSourceProbe {
    provider_id: string;
    status: LyricsSourceProbeStatus;
    detail: string | null;
}

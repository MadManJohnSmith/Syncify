// Barrel split from api/types.ts; tipos espejo de los comandos Rust.
// ==============================================
// SETTINGS TYPES
// ==============================================

export interface AppSettings {
    download_path: string;
    preferred_quality: string;
}

export type PathStatus = 'valid' | 'missing' | 'not_writable' | 'unavailable';

export interface DownloadSettingsDto {
    library_root: string;
    staging_root: string;
    path_status: PathStatus;
    free_space_bytes: number | null;
}

// ==============================================
// SPRINT 1: SERVICE PREFERENCES & SYNC SETTINGS
// ==============================================

export interface ServicePreference {
    id: number;
    service_name: string;
    priority: number;
    auto_import_enabled: boolean;
}

export interface SyncSettings {
    id: number;
    auto_sync_enabled: boolean;
    sync_interval_value: number;
    sync_interval_unit: 'minutes' | 'hours' | 'days';
    sync_on_startup: boolean;
    background_download: boolean;
    max_concurrent_downloads: number;
    rate_limit_delay_ms: number;
    pause_on_metered: boolean;
    pause_on_low_battery: boolean;
}

// #197 (SB02): `incremental_sync` retirado del contrato; la columna
// (DEFAULT 1) permanece en BD sin lectores.
export interface ServiceSyncSettings {
    id: number;
    service_name: string;
    sync_favorites: boolean;
    sync_playlists: boolean;
    sync_albums: boolean;
    last_synced: string | null;
}

// ==============================================
// SPRINT 2: DOWNLOADS + FILE SETTINGS
// ==============================================

export interface QualityPreference {
    id: number;
    service_name: string;
    max_quality: string;
    preferred_format: string;
    fallback_quality: string;
    fallback_format: string;
}

export interface EffectiveDownloadPreferences {
    downloadPath: string;
    stagingPath: string;
    pathStatus: PathStatus;
    freeSpaceBytes: number | null;
    maxQuality: string;
    preferredFormat: string;
    fallbackAction: string;
    allowDowngrade: boolean;
    strictQuality: boolean;
    preferredDownloadService: string | null;
    servicePriorityOrder: string[];
    serviceQualities: QualityPreference[];
    maxConcurrentDownloads: number;
    rateLimitDelayMs: number;
    maxRetries: number;
    retryDelaySeconds: number;
    generateLyricsLrc: boolean;
    generateCoverArt: boolean;
    generateAnimatedCover: boolean;
    /** #623: opt-in embed of the animated WebP as the FLAC CoverFront block. */
    embedAnimatedCover: boolean;
    generateBooklet: boolean;
    generateArtistSidecars: boolean;
    autoSyncEnabled: boolean;
    syncIntervalValue: number;
    syncIntervalUnit: 'minutes' | 'hours' | 'days';
    syncOnStartup: boolean;
    backgroundDownload: boolean;
    pauseOnMetered: boolean;
    pauseOnLowBattery: boolean;
    folderTemplate: string;
    fileTemplate: string;
    artistSeparator: string;
    replaceSpacesWith: string | null;
    maxPathLength: number;
}

export interface FolderSettings {
    id: number;
    base_folder: string;
    folder_template: string;
    file_template: string;
    artist_separator: string;
    replace_spaces_with: string | null;
    max_path_length: number;
    fallback_action: string;
}

export interface AudioProcessingSettings {
    id: number;
    replay_gain_mode: string;
    target_loudness_lufs: number;
    transcode_enabled: boolean;
    transcode_format: string;
    transcode_bitrate: number;
    keep_original_after_transcode: boolean;
    embed_lyrics: boolean;
    embed_artwork: boolean;
    artwork_max_size: number;
}

/**
 * P06b (#414): ajuste de crossfade entre pistas.
 *
 * `seconds` va de 0 a 12; `0` desactiva la mezcla y deja la reproducción
 * gapless. Espeja `CrossfadeSettings` de Rust.
 */
export interface CrossfadeSettings {
    seconds: number;
}

/**
 * P07b (#415) y P08 (#139): ganancia de reproducción.
 *
 * Ajuste propio (modo + target LUFS), separado del `replay_gain_mode` de
 * `AudioProcessingSettings`, que etiqueta las descargas. `agc` es la
 * nivelación dinámica alternativa a ReplayGain: el modo es único, así que
 * ambos no pueden estar activos a la vez. Espeja
 * `PlaybackGainMode`/`PlaybackGainSettings` de Rust.
 */
export type PlaybackGainMode = 'off' | 'track' | 'album' | 'agc';

export interface PlaybackGainSettings {
    mode: PlaybackGainMode;
    target_lufs: number;
}

/**
 * P09b (#428): tipo de banda del EQ paramétrico. Espeja
 * `PlayerEqBandKind` de Rust y el motor de #427.
 */
export type PlayerEqBandKind = 'peak' | 'low_shelf' | 'high_shelf' | 'low_pass' | 'high_pass';

/**
 * Una banda del EQ. La frecuencia va en Hz, la Q u pendiente de estantería
 * en el rango del motor y la ganancia en dB (ignorada en paso bajo/alto).
 */
export interface PlayerEqBand {
    kind: PlayerEqBandKind;
    frequency_hz: number;
    q: number;
    gain_db: number;
}

/**
 * Ajuste de EQ completo: de 0 a 10 bandas; vacío = plano. Espeja
 * `PlayerEqSettings` de Rust.
 */
export interface PlayerEqSettings {
    bands: PlayerEqBand[];
}

/**
 * Available OS audio output device reported by `player_list_output_devices`.
 */
export interface AudioOutputDevice {
    id: string;
    name: string;
    is_default: boolean;
}

/**
 * Complete output device selection and active sink status from the native player.
 */
export interface AudioOutputDevicesState {
    devices: AudioOutputDevice[];
    selected_device_id: string | null;
    selected_device_name: string | null;
    active_device_id: string | null;
    active_device_name: string | null;
    using_default: boolean;
    fallback_reason: string | null;
}

// ==============================================
// SPRINT 5: ADVANCED SETTINGS & POLISH
// ==============================================

export interface AdvancedSettings {
    id: number;
    // Logging settings
    log_level: string;
    log_to_file: boolean;
    log_file_max_size_mb: number;
    log_file_retention_days: number;
    // Worker settings
    max_concurrent_downloads: number;
    max_concurrent_imports: number;
    worker_timeout_seconds: number;
    // Cache settings  
    cache_enabled: boolean;
    cache_max_size_mb: number;
    cache_ttl_hours: number;
    // Matching settings
    fuzzy_match_threshold: number;
    use_acoustic_fingerprinting: boolean;
    prefer_exact_matches: boolean;
    // Network settings
    request_timeout_seconds: number;
    max_retries: number;
    retry_delay_seconds: number;
    use_proxy: boolean;
    proxy_url: string | null;
    // Debug settings
    debug_mode: boolean;
    verbose_api_logging: boolean;
}

export interface MetadataPreferences {
    id: number;
    enable_musicbrainz: boolean;
    enable_lastfm: boolean;
    enable_acoustid: boolean;
    overwrite_on_reimport: boolean;
    preserve_custom_tags: boolean;
    multi_value_separator: string;
    write_releasetype: boolean;
    write_label: boolean;
    write_work_composer: boolean;
    write_musicbrainz_ids: boolean;
    write_download_source: boolean;
    write_download_date: boolean;
    write_only_available_on: boolean;
    write_not_available_streaming: boolean;
    write_quality_score: boolean;
    write_lyrics_tags: boolean;
    write_enriched_tags_to_downloads: boolean;
    write_enriched_tags_to_external: boolean;
    weight_album: number;
    weight_isrc: number;
    weight_mb_id: number;
    weight_cover: number;
    weight_year: number;
    weight_genre: number;
}

export interface DiagnosticResult {
    check_name: string;
    status: string;
    message: string;
    duration_ms: number;
}

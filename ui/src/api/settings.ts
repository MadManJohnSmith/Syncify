/**
 * Settings API
 * 
 * Tauri commands for application settings.
 */

import { invokeCommand } from './tauri';
import { trackSave } from './saveStatus';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';
import { asArray, asNumber, asRecord } from './normalize';
import type {
    AppSettings,
    HealthCheck,
    DependencyCheckResult,
    BridgeResult,
    ServicePreference,
    SyncSettings,
    ServiceSyncSettings,
    QualityPreference,
    FolderSettings,
    AudioProcessingSettings,
    CrossfadeSettings,
    PlaybackGainMode,
    PlaybackGainSettings,
    PlayerEqBand,
    PlayerEqBandKind,
    PlayerEqSettings,
    LyricsProviderSetting,
    LyricsConfig,
    MetadataPreferences,
    DownloadSettingsDto,
    PathStatus,
    EffectiveDownloadPreferences,
} from './types';

// ==============================================
// SETTINGS
// ==============================================

/**
 * Get application settings
 */
export async function getSettings(): Promise<AppSettings> {
    return invokeCommand<AppSettings>('get_app_settings');
}

/**
 * Get the OS-aware default download path
 */
export async function getDefaultDownloadPath(): Promise<string> {
    return invokeCommand<string>('get_default_download_path');
}

/**
 * Save application settings
 */
export async function saveSettings(settings: AppSettings): Promise<string> {
    return invokeCommand<string>('service_save_settings', { settings });
}

/**
 * Get multiple settings by keys mapping them to a string dictionary
 */
export async function getSettingsByKeys(keys: string[]): Promise<Record<string, string>> {
    return invokeCommand<Record<string, string>>('get_kv_settings', { keys });
}

/**
 * Save a single setting
 */
export async function saveSetting(key: string, value: string): Promise<void> {
    return trackSave(invokeCommand<void>('save_setting', { key, value }));
}

/**
 * Save multiple settings via batch transaction
 */
export async function saveSettingsBatch(settings: Record<string, string>): Promise<void> {
    return trackSave(invokeCommand<void>('save_settings_batch', { settings }));
}

// ==============================================
// HEALTH CHECK
// ==============================================

/**
 * Run health check
 */
export async function runHealthCheck(): Promise<HealthCheck> {
    return invokeCommand<HealthCheck>('run_health_check');
}

// ==============================================
// DEPENDENCY MANAGEMENT
// ==============================================

/**
 * Check all dependencies
 */
export async function checkDependencies(): Promise<DependencyCheckResult> {
    return invokeCommand<DependencyCheckResult>('check_dependencies');
}

/**
 * Install a specific dependency
 */
export async function installDependency(name: string): Promise<BridgeResult> {
    return invokeCommand<BridgeResult>('install_dependency', { name });
}

/**
 * Install all dependencies
 */
export async function installAllDependencies(): Promise<BridgeResult> {
    return invokeCommand<BridgeResult>('install_all_dependencies');
}

/**
 * Ensure a dependency is available
 */
export async function ensureDependency(name: string): Promise<BridgeResult> {
    return invokeCommand<BridgeResult>('ensure_dependency', { name });
}

// ==============================================
// SPRINT 1: SERVICE PREFERENCES & SYNC SETTINGS
// ==============================================

/**
 * Get all service preferences ordered by priority
 */
export async function getServicePreferences(): Promise<ServicePreference[]> {
    return invokeCommand<ServicePreference[]>('get_service_preferences');
}

/**
 * Update a service preference's auto-import setting
 */
export async function updateServicePreference(
    serviceName: string,
    autoImportEnabled: boolean
): Promise<ServicePreference> {
    return trackSave(invokeCommand<ServicePreference>('update_service_preference', {
        serviceName,
        autoImportEnabled,
    }));
}

/**
 * Reorder service priorities based on the provided order
 */
export async function reorderServicePriorities(
    serviceNames: string[]
): Promise<ServicePreference[]> {
    return trackSave(invokeCommand<ServicePreference[]>('reorder_service_priorities', {
        serviceNames,
    }));
}

/**
 * Get global sync settings
 */
export async function getSyncSettings(): Promise<SyncSettings> {
    return invokeCommand<SyncSettings>('get_sync_settings');
}

/**
 * Update global sync settings
 */
export async function updateSyncSettings(settings: SyncSettings): Promise<SyncSettings> {
    return trackSave(invokeCommand<SyncSettings>('update_sync_settings', { settings }));
}

/**
 * Get per-service sync settings
 */
export async function getServiceSyncSettings(): Promise<ServiceSyncSettings[]> {
    return invokeCommand<ServiceSyncSettings[]>('get_service_sync_settings');
}

/**
 * Update per-service sync settings
 */
// #197 (SB02): `incrementalSync` fuera del contrato de sync por servicio.
export async function updateServiceSyncSettings(
    serviceName: string,
    syncFavorites: boolean,
    syncPlaylists: boolean,
    syncAlbums: boolean
): Promise<ServiceSyncSettings> {
    return trackSave(invokeCommand<ServiceSyncSettings>('update_service_sync_settings', {
        serviceName,
        syncFavorites,
        syncPlaylists,
        syncAlbums,
    }));
}

// ==============================================
// SPRINT 2: DOWNLOADS + FILE SETTINGS
// ==============================================

/** Preferred download account per service (D09, `service_preferred_accounts`). */
export interface ServicePreferredAccount {
    service_name: string;
    account_id: number;
    updated_at: string;
}

/**
 * Read the preferred download account of every service.
 */
export async function getServicePreferredAccounts(): Promise<ServicePreferredAccount[]> {
    const raw = await invokeCommand<unknown>('get_service_preferred_accounts');
    return asArray<ServicePreferredAccount>(raw);
}

/**
 * Set (or clear with `null`) the preferred download account of a service.
 * The preference is soft: the resolver still falls back when it cannot serve.
 */
export async function setServicePreferredAccount(
    serviceName: string,
    accountId: number | null
): Promise<ServicePreferredAccount | null> {
    return trackSave(invokeCommand<ServicePreferredAccount | null>('set_service_preferred_account', {
        serviceName,
        accountId,
    }));
}

/**
 * Per-service quality caps the worker actually applies
 * (`service_max_quality_rank` in `commands/settings.rs`). `inherit` delegates
 * to the global ceiling; high/lossless/hires are the three real caps.
 */
export const WORKER_QUALITY_TIERS = ['inherit', 'high', 'lossless', 'hires'] as const;
export type WorkerQualityTier = (typeof WORKER_QUALITY_TIERS)[number];

/**
 * Fold a stored/legacy value into the worker vocabulary. Aliases the worker
 * understands (`master`→hires, `normal`→high, `any`→no cap≈hires) map to their
 * real tier; anything unknown behaves like `inherit` (no service cap).
 */
export function normalizeServiceQuality(raw: unknown): WorkerQualityTier {
    const value = typeof raw === 'string' ? raw.trim().toLowerCase() : '';
    if (!value) return 'inherit';
    if (['high', 'normal', '320', '320kbps', 'medium'].includes(value)) return 'high';
    if (['lossless', 'cd', 'flac', '16-44', 'flac_16'].includes(value)) return 'lossless';
    if (['hires', 'hi_res', 'hi-res', 'hi_res_lossless', 'hires_lossless', 'master', '24-96', '24-192', 'flac_24'].includes(value)) return 'hires';
    if (['any', 'best', 'auto', 'unlimited'].includes(value)) return 'hires';
    return 'inherit';
}

/**
 * Quality label a download should ask for, combining the strictest supplied
 * caps (global ceiling and/or the per-service `quality_preferences` row).
 * Missing, `inherit`, or `any` caps add no restriction, so the fallback is
 * `hires`: ask for the best tier and let the worker clamp it per service
 * (S203) instead of pinning every download to 16/44.1.
 */
export function downloadQualityLabelForCaps(...caps: Array<string | null | undefined>): string {
    const rank: Record<WorkerQualityTier, number> = {
        high: 1,
        lossless: 2,
        hires: 3,
        inherit: 3,
    };
    let label: WorkerQualityTier = 'hires';
    for (const cap of caps) {
        const tier = normalizeServiceQuality(cap);
        if (rank[tier] < rank[label]) label = tier;
    }
    return label;
}

/**
 * Get quality preferences for all services
 */
export async function getQualityPreferences(): Promise<QualityPreference[]> {
    return invokeCommand<QualityPreference[]>('get_quality_preferences');
}

/**
 * Update quality preference for a service
 */
export async function updateQualityPreference(
    serviceName: string,
    maxQuality: string,
    preferredFormat: string,
    fallbackQuality: string,
    fallbackFormat: string
): Promise<QualityPreference> {
    return trackSave(invokeCommand<QualityPreference>('update_quality_preference', {
        serviceName,
        maxQuality,
        preferredFormat,
        fallbackQuality,
        fallbackFormat,
    }));
}

/**
 * Get folder settings
 */
export async function getFolderSettings(): Promise<FolderSettings> {
    return invokeCommand<FolderSettings>('get_folder_settings');
}

/**
 * Update folder settings
 */
export async function updateFolderSettings(settings: FolderSettings): Promise<FolderSettings> {
    return trackSave(invokeCommand<FolderSettings>('update_folder_settings', { settings }));
}

/**
 * Preview folder path for a track
 */
export async function previewFolderPath(trackId: number): Promise<string> {
    return invokeCommand<string>('preview_folder_path', { trackId });
}

/**
 * Get audio processing settings
 */
export async function getAudioProcessingSettings(): Promise<AudioProcessingSettings> {
    return invokeCommand<AudioProcessingSettings>('get_audio_processing_settings');
}

/**
 * Update audio processing settings
 */
export async function updateAudioProcessingSettings(
    settings: AudioProcessingSettings
): Promise<AudioProcessingSettings> {
    return trackSave(invokeCommand<AudioProcessingSettings>('update_audio_processing_settings', { settings }));
}

// ==============================================
// P06b (#414): CROSSFADE
// ==============================================

/** Tope del ajuste de crossfade, en segundos (espejo del motor de #407). */
export const CROSSFADE_MAX_SECONDS = 12;

/**
 * Acota un valor al rango que admite el ajuste (0–12 s).
 *
 * La vista usa esta función antes de persistir para que un arrastre o un
 * payload inesperado no pueda salir del rango; el backend vuelve a validar.
 */
export function clampCrossfadeSeconds(value: number): number {
    if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0) return 0;
    return Math.min(CROSSFADE_MAX_SECONDS, value);
}

/**
 * Get the crossfade setting (0–12 s; 0 = gapless).
 */
export async function getCrossfadeSettings(): Promise<CrossfadeSettings> {
    const raw = await invokeCommand<CrossfadeSettings | null>('get_crossfade_settings');
    const seconds = typeof raw?.seconds === 'number' ? raw.seconds : 0;
    return { seconds: clampCrossfadeSeconds(seconds) };
}

/**
 * Persist the crossfade setting. The value is clamped to 0–12 s here and
 * validated again by the backend.
 */
export async function setCrossfadeSettings(seconds: number): Promise<CrossfadeSettings> {
    const clamped = clampCrossfadeSeconds(seconds);
    const raw = await trackSave(invokeCommand<CrossfadeSettings | null>('set_crossfade_settings', {
        seconds: clamped,
    }));
    const persisted = typeof raw?.seconds === 'number' ? raw.seconds : clamped;
    return { seconds: clampCrossfadeSeconds(persisted) };
}

// ==============================================
// P07b (#415): PLAYBACK GAIN
// ==============================================

/** Suelo del target de reproducción, en LUFS (espejo de Rust). */
export const PLAYBACK_GAIN_TARGET_MIN_LUFS = -35;
/** Techo del target de reproducción, en LUFS (espejo de Rust). */
export const PLAYBACK_GAIN_TARGET_MAX_LUFS = -6;
/**
 * Target por defecto: la referencia ReplayGain 2.0 (-18 LUFS), igual que el
 * motor de #408; con ella la etiqueta se aplica sin desplazamiento.
 */
export const PLAYBACK_GAIN_TARGET_DEFAULT_LUFS = -18;

export function isPlaybackGainMode(value: unknown): value is PlaybackGainMode {
    return value === 'off' || value === 'track' || value === 'album' || value === 'agc';
}

/**
 * Acota el target a -35..-6 LUFS. Un valor no finito cae al target por
 * defecto; la vista usa esta función antes de persistir para que un arrastre
 * o un payload inesperado no pueda salir del rango. El backend revalida.
 */
export function clampPlaybackGainTargetLufs(value: number): number {
    if (typeof value !== 'number' || !Number.isFinite(value)) {
        return PLAYBACK_GAIN_TARGET_DEFAULT_LUFS;
    }
    return Math.min(
        PLAYBACK_GAIN_TARGET_MAX_LUFS,
        Math.max(PLAYBACK_GAIN_TARGET_MIN_LUFS, value),
    );
}

function normalizePlaybackGainSettings(raw: unknown): PlaybackGainSettings {
    const record = asRecord(raw);
    const mode = isPlaybackGainMode(record?.mode) ? record.mode : 'off';
    const target = typeof record?.target_lufs === 'number'
        ? clampPlaybackGainTargetLufs(record.target_lufs)
        : PLAYBACK_GAIN_TARGET_DEFAULT_LUFS;
    return { mode, target_lufs: target };
}

/**
 * Get the playback gain setting (off/track/album/agc and target LUFS).
 */
export async function getPlaybackGainSettings(): Promise<PlaybackGainSettings> {
    const raw = await invokeCommand<PlaybackGainSettings | null>('get_playback_gain_settings');
    return normalizePlaybackGainSettings(raw);
}

/**
 * Persist the playback gain setting. Mode and target are normalized here and
 * validated again by the backend; the returned value is what SQLite holds.
 */
export async function setPlaybackGainSettings(
    settings: PlaybackGainSettings,
): Promise<PlaybackGainSettings> {
    const payload = normalizePlaybackGainSettings(settings);
    const raw = await trackSave(invokeCommand<PlaybackGainSettings | null>('set_playback_gain_settings', {
        settings: payload,
    }));
    return normalizePlaybackGainSettings(raw ?? payload);
}

// ==============================================
// P09b (#428): PLAYER EQUALIZER
// ==============================================

/** Máximo de bandas que admite el motor (#427) y la persistencia. */
export const EQ_MAX_BANDS = 10;
/** Rango de frecuencia editable, en Hz (el motor satura al diseñar). */
export const EQ_MIN_FREQUENCY_HZ = 10;
/** Techo de frecuencia editable, en Hz. */
export const EQ_MAX_FREQUENCY_HZ = 20_000;
/** Rango de Q editable. */
export const EQ_MIN_Q = 0.1;
/** Techo de Q editable. */
export const EQ_MAX_Q = 10;
/** Ganancia máxima por banda, en dB (simétrica). */
export const EQ_MAX_GAIN_DB = 24;
/** Frecuencia de una banda nueva hasta que el usuario la mueva. */
export const EQ_DEFAULT_FREQUENCY_HZ = 1_000;
/** Q de una banda nueva: respuesta máximamente plana. */
export const EQ_DEFAULT_Q = Math.SQRT1_2;

const EQ_BAND_KINDS: readonly PlayerEqBandKind[] = [
    'peak',
    'low_shelf',
    'high_shelf',
    'low_pass',
    'high_pass',
];

export function isPlayerEqBandKind(value: unknown): value is PlayerEqBandKind {
    return typeof value === 'string' && (EQ_BAND_KINDS as readonly string[]).includes(value);
}

function clampEqNumber(value: unknown, min: number, max: number, fallback: number): number {
    const parsed = asNumber(value, fallback);
    return Math.min(max, Math.max(min, parsed));
}

/**
 * Normaliza una banda suelta. Un payload ausente o con un tipo desconocido
 * cae a una campana; el resto se acota al rango del motor.
 */
export function normalizePlayerEqBand(raw: unknown): PlayerEqBand {
    const record = asRecord(raw);
    const kind = isPlayerEqBandKind(record?.kind) ? record.kind : 'peak';
    const gain = kind === 'low_pass' || kind === 'high_pass'
        ? 0
        : clampEqNumber(record?.gain_db, -EQ_MAX_GAIN_DB, EQ_MAX_GAIN_DB, 0);
    return {
        kind,
        frequency_hz: clampEqNumber(
            record?.frequency_hz,
            EQ_MIN_FREQUENCY_HZ,
            EQ_MAX_FREQUENCY_HZ,
            EQ_DEFAULT_FREQUENCY_HZ,
        ),
        q: clampEqNumber(record?.q, EQ_MIN_Q, EQ_MAX_Q, EQ_DEFAULT_Q),
        gain_db: gain,
    };
}

/**
 * Normaliza el ajuste completo: descarta lo que no sea una banda, acota cada
 * valor y recorta a diez. Un payload nulo equivale al plano.
 */
export function normalizePlayerEqSettings(raw: unknown): PlayerEqSettings {
    const record = asRecord(raw);
    const bands = asArray(record?.bands)
        .slice(0, EQ_MAX_BANDS)
        .map(normalizePlayerEqBand);
    return { bands };
}

/** Banda inicial de una fila nueva del editor. */
export function createDefaultEqBand(frequency_hz: number = EQ_DEFAULT_FREQUENCY_HZ): PlayerEqBand {
    return normalizePlayerEqBand({
        kind: 'peak',
        frequency_hz,
        q: EQ_DEFAULT_Q,
        gain_db: 0,
    });
}

/**
 * Get the persisted player equalizer (flat when unset). The wrapper
 * normalizes every field so a corrupt row can never crash the editor.
 */
export async function getPlayerEqSettings(): Promise<PlayerEqSettings> {
    const raw = await invokeCommand<PlayerEqSettings | null>('get_player_eq_settings');
    return normalizePlayerEqSettings(raw);
}

/**
 * Persist the player equalizer. The payload is normalized and bounded here and
 * validated again by the backend; the returned value is what SQLite holds.
 */
export async function setPlayerEqSettings(settings: PlayerEqSettings): Promise<PlayerEqSettings> {
    const payload = normalizePlayerEqSettings(settings);
    const raw = await trackSave(invokeCommand<PlayerEqSettings | null>('set_player_eq_settings', {
        settings: payload,
    }));
    return normalizePlayerEqSettings(raw ?? payload);
}

/** Library loudness normalization statistics (matches Rust LoudnessStats). */
export interface LoudnessStats {
    total_tracks: number;
    normalized_tracks: number;
    pending_normalization: number;
    average_loudness_lufs: number | null;
}

/**
 * Get library loudness normalization statistics (IN-5: exposed capability).
 */
export async function getLoudnessStats(): Promise<LoudnessStats> {
    const raw = await invokeCommand<unknown>('get_loudness_stats');
    const rec = asRecord(raw);
    const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0);
    return {
        total_tracks: num(rec?.total_tracks),
        normalized_tracks: num(rec?.normalized_tracks),
        pending_normalization: num(rec?.pending_normalization),
        average_loudness_lufs: typeof rec?.average_loudness_lufs === 'number' ? rec.average_loudness_lufs : null,
    };
}

export interface DownloadSettings {

    download_path: string;
    download_path_configured?: boolean;
    temporary_root?: string;
    concurrent_downloads: number;
    fallback_action: string;
    quality_preferences?: QualityPreference[];
    folder_settings?: FolderSettings;
}

export interface PathValidationResult {
    valid: boolean;
    exists: boolean;
    is_dir: boolean;
    is_writable: boolean;
    available_bytes: number;
    drive_mounted: boolean;
    canonical_path: string;
    error_message?: string | null;
}

export type { DownloadSettingsDto, PathStatus, EffectiveDownloadPreferences } from './types';

/**
 * Raw wire contract of the `get_download_settings` command.
 *
 * The canonical Rust DTO (`DownloadSettingsDto` in commands/settings.rs) uses
 * snake_case fields, while legacy builds exposed several alternative key names;
 * every field is optional because `getDownloadSettings()` tolerates all shapes
 * and derives safe defaults for anything missing.
 */
export interface RawDownloadSettingsResponse {
    // Canonical library root / download path spellings
    library_root?: string | null;
    download_path?: string;
    download_path_configured?: boolean;
    base_folder?: string;
    dl_download_path?: string;
    // Canonical staging root / temp path spellings
    staging_root?: string | null;
    temporary_root?: string | null;
    temp_dir?: string;
    dl_temp_dir?: string;
    // Concurrency and fallback behaviour
    max_concurrent_downloads?: number;
    concurrent_downloads?: number;
    fallback_action?: string;
    // Folder template fields
    folder_template?: string;
    file_template?: string;
    artist_separator?: string;
    replace_spaces_with?: string | null;
    max_path_length?: number;
}

/**
 * Get canonical effective download preferences
 */
export async function getEffectiveDownloadPreferences(): Promise<EffectiveDownloadPreferences> {
    return invokeCommand<EffectiveDownloadPreferences>('get_effective_download_preferences');
}

/**
 * Save canonical effective download preferences atomically
 */
export async function saveEffectiveDownloadPreferences(
    preferences: EffectiveDownloadPreferences
): Promise<EffectiveDownloadPreferences> {
    return invokeCommand<EffectiveDownloadPreferences>('save_effective_download_preferences', { preferences });
}


/**
 * Normalizes any download settings shape into DownloadSettingsDto
 */
export function deriveStagingRoot(libraryRoot: unknown): string {
    if (typeof libraryRoot !== 'string' || !libraryRoot.trim()) return '';
    const trimmed = libraryRoot.trim().replace(/[\\/]+$/, '');
    if (!trimmed) return '';
    const sep = trimmed.includes('/') && !trimmed.includes('\\') ? '/' : '\\';
    return `${trimmed}${sep}.staging`;
}

export function determinePathStatus(validation: PathValidationResult | null | undefined): PathStatus {
    if (!validation) return 'valid';
    if (!validation.drive_mounted) return 'unavailable';
    if (!validation.exists) return 'missing';
    if (!validation.is_writable) return 'not_writable';
    if (validation.valid) return 'valid';
    return 'unavailable';
}

/**
 * Get default temporary staging directory
 */
export async function getDefaultTempPath(): Promise<string> {
    try {
        return await invokeCommand<string>('get_default_temp_path');
    } catch {
        return '';
    }
}

/**
 * Validate directory existence, drive mount, writability, and space
 */
export async function validateDirectoryPath(path: string): Promise<PathValidationResult> {
    try {
        return await invokeCommand<PathValidationResult>('validate_directory_path', { path });
    } catch (err) {
        return {
            valid: false,
            exists: false,
            is_dir: false,
            is_writable: false,
            available_bytes: 0,
            drive_mounted: false,
            canonical_path: path,
            error_message: String(err),
        };
    }
}

/**
 * Set max concurrent downloads on active worker
 */
export async function setMaxConcurrentDownloads(max: number): Promise<void> {
    return trackSave(invokeCommand<void>('set_max_concurrent_downloads', { max }));
}

/**
 * Fallback actions the worker actually applies. `prompt` was offered by the
 * old selector but no worker branch implements it, so it is gone: the UI must
 * not promise a decision the backend will never make.
 */
export const SUPPORTED_FALLBACK_ACTIONS = ['try_next', 'skip'] as const;
export type WorkerFallbackAction = (typeof SUPPORTED_FALLBACK_ACTIONS)[number];

/**
 * Fold any stored/legacy/unknown value into the worker vocabulary. `skip`
 * means "fail rather than degrade"; everything else (including the retired
 * `prompt`) behaves as the default `try_next`.
 */
export function normalizeFallbackAction(raw: unknown): WorkerFallbackAction {
    return raw === 'skip' ? 'skip' : 'try_next';
}

/**
 * Update fallback action setting
 */
export async function updateFallbackAction(fallbackAction: string): Promise<FolderSettings> {
    const normalized = normalizeFallbackAction(fallbackAction);
    try {
        return await trackSave(invokeCommand<FolderSettings>('update_fallback_action', { fallbackAction: normalized }));
    } catch {
        const folder = await getFolderSettings();
        folder.fallback_action = normalized;
        return updateFolderSettings(folder);
    }
}

/**
 * Get unified DownloadSettingsDto contract
 */
export async function getUnifiedDownloadSettings(): Promise<DownloadSettingsDto> {
    const raw = await getDownloadSettings();
    const library_root = raw.download_path || '';
    const derived_staging = deriveStagingRoot(library_root);
    const staging_root = raw.temporary_root || derived_staging;

    let path_status: PathStatus = 'valid';
    let free_space_bytes: number | null = null;

    if (library_root) {
        try {
            const validation = await validateDirectoryPath(library_root);
            path_status = determinePathStatus(validation);
            free_space_bytes = validation.available_bytes ?? null;
        } catch {
            path_status = 'unavailable';
        }
    } else {
        path_status = 'missing';
    }

    return {
        library_root,
        staging_root,
        path_status,
        free_space_bytes,
    };
}

/**
 * Get consolidated download settings
 */
export async function getDownloadSettings(): Promise<DownloadSettings> {
    try {
        const res = await invokeCommand<RawDownloadSettingsResponse | null>('get_download_settings');
        if (res) {
            const path = res.library_root ?? res.download_path ?? res.base_folder ?? res.dl_download_path ?? '';
            const temp = res.staging_root ?? res.temporary_root ?? res.temp_dir ?? res.dl_temp_dir ?? deriveStagingRoot(path);
            return {
                download_path: path,
                download_path_configured: res.download_path_configured === true,
                temporary_root: temp,
                concurrent_downloads: res.max_concurrent_downloads ?? res.concurrent_downloads ?? 3,
                fallback_action: res.fallback_action ?? 'try_next',
                folder_settings: {
                    id: 1,
                    base_folder: path,
                    folder_template: res.folder_template ?? '{AlbumArtist}/{Album}',
                    file_template: res.file_template ?? '{TrackNumber:pad2} - {Title}',
                    artist_separator: res.artist_separator ?? ', ',
                    replace_spaces_with: res.replace_spaces_with ?? null,
                    max_path_length: res.max_path_length ?? 255,
                    fallback_action: res.fallback_action ?? 'try_next',
                }
            };
        }
    } catch {
        // Fallback to KV and folder settings
    }

    const generalKeys = [
        'dl_concurrent_downloads',
        'dl_retry_failed',
        'dl_download_path',
        'download_dir',
        'dl_temp_dir',
        'temp_dir',
        'dl_create_artist_folder',
        'dl_create_album_folder'
    ];
    const [folder, quality, kvRaw, defaultPath] = await Promise.all([
        getFolderSettings().catch(() => null),
        getQualityPreferences().catch(() => []),
        getSettingsByKeys(generalKeys).catch(() => ({} as Record<string, string>)),
        getDefaultDownloadPath().catch(() => ''),
    ]);
    const kv = (kvRaw || {}) as Record<string, string>;
    const configuredPath = (kv.dl_download_path ?? kv.download_dir ?? '').trim();
    const folderBase = (folder?.base_folder ?? '').trim();
    const downloadPathConfigured = configuredPath.length > 0 || folderBase.length > 0;
    const resolvedPath = configuredPath || folderBase || defaultPath || '';
    const configuredTemp = (kv.dl_temp_dir ?? kv.temp_dir ?? '').trim();
    const resolvedTemp = configuredTemp || deriveStagingRoot(resolvedPath);

    return {
        download_path: resolvedPath,
        download_path_configured: downloadPathConfigured,
        temporary_root: resolvedTemp,
        concurrent_downloads: parseInt(kv.dl_concurrent_downloads || '3', 10),
        fallback_action: folder?.fallback_action || 'try_next',
        quality_preferences: quality || [],
        folder_settings: folder || undefined,
    };
}

/**
 * Save consolidated download settings
 */
export async function saveDownloadSettings(settings: Partial<DownloadSettings>): Promise<void> {
    try {
        await invokeCommand<void>('save_download_settings', { settings });
    } catch {
        const batch: Record<string, string> = {};
        if (settings.download_path !== undefined) {
            batch.dl_download_path = settings.download_path;
            batch.download_dir = settings.download_path;
        }
        if (settings.temporary_root !== undefined) {
            batch.dl_temp_dir = settings.temporary_root;
            batch.temp_dir = settings.temporary_root;
        }
        if (settings.concurrent_downloads !== undefined) {
            batch.dl_concurrent_downloads = settings.concurrent_downloads.toString();
            try {
                await setMaxConcurrentDownloads(settings.concurrent_downloads);
            } catch (err) {
                console.warn('Failed to set worker live concurrency:', err);
            }
        }
        if (Object.keys(batch).length > 0) {
            await saveSettingsBatch(batch);
        }
        if (settings.folder_settings || settings.download_path !== undefined || settings.fallback_action !== undefined) {
            const currentFolder = settings.folder_settings ?? await getFolderSettings();
            if (settings.download_path !== undefined) currentFolder.base_folder = settings.download_path;
            if (settings.fallback_action !== undefined) currentFolder.fallback_action = settings.fallback_action;
            await updateFolderSettings(currentFolder);
        }
    }
}

// ==============================================
// SPRINT 3: LYRICS TAB + SETTINGS
// ==============================================

/**
 * Get all lyrics provider settings ordered by priority
 */
export async function getLyricsProviders(): Promise<LyricsProviderSetting[]> {
    return invokeCommand<LyricsProviderSetting[]>('get_lyrics_providers');
}

/**
 * Update a lyrics provider setting
 */
export async function updateLyricsProvider(
    providerId: string,
    enabled: boolean,
    priority: number
): Promise<LyricsProviderSetting> {
    return trackSave(invokeCommand<LyricsProviderSetting>('update_lyrics_provider', {
        providerId,
        enabled,
        priority,
    }));
}

/**
 * Reorder lyrics providers
 */
export async function reorderLyricsProviders(
    providerIds: string[]
): Promise<LyricsProviderSetting[]> {
    return trackSave(invokeCommand<LyricsProviderSetting[]>('reorder_lyrics_providers', {
        providerIds,
    }));
}

/**
 * Get lyrics configuration
 */
export async function getLyricsConfig(): Promise<LyricsConfig> {
    return invokeCommand<LyricsConfig>('get_lyrics_config');
}

/**
 * Update lyrics configuration
 */
export async function updateLyricsConfig(config: LyricsConfig): Promise<LyricsConfig> {
    return trackSave(invokeCommand<LyricsConfig>('update_lyrics_config', { config }));
}

/**
 * Test a lyrics provider connection
 */
export async function testLyricsProvider(providerId: string): Promise<boolean> {
    return invokeCommand<boolean>('test_lyrics_provider', { providerId });
}

// ==============================================
// SPRINT 4: DASHBOARD + LIBRARY DETAIL VIEWS API
// ==============================================


// Export as namespace
/**
 * ADR-0032: how animated and static covers coexist when animated FLAC embedding is enabled.
 */
export const ANIMATED_COVER_COEXISTENCE_KEY = 'dl_animated_cover_coexistence';
export const ANIMATED_COVER_COEXISTENCE_MODES = [
    'animated_in_static_out',
    'both_embedded',
] as const;
export type AnimatedCoverCoexistenceMode = (typeof ANIMATED_COVER_COEXISTENCE_MODES)[number];

export function normalizeAnimatedCoverCoexistence(raw: unknown): AnimatedCoverCoexistenceMode {
    const value = typeof raw === 'string' ? raw.trim().toLowerCase() : '';
    if (value === 'both_embedded') return 'both_embedded';
    return 'animated_in_static_out';
}

export async function getAnimatedCoverCoexistence(): Promise<AnimatedCoverCoexistenceMode> {
    const kv = await getSettingsByKeys([ANIMATED_COVER_COEXISTENCE_KEY]);
    return normalizeAnimatedCoverCoexistence(kv?.[ANIMATED_COVER_COEXISTENCE_KEY]);
}

export async function saveAnimatedCoverCoexistence(mode: AnimatedCoverCoexistenceMode): Promise<void> {
    await saveSetting(ANIMATED_COVER_COEXISTENCE_KEY, normalizeAnimatedCoverCoexistence(mode));
}

export const settingsApi = {
    getSettings,
    getDefaultDownloadPath,
    getLoudnessStats,
    saveSettings,
    getSettingsByKeys,
    saveSetting,
    saveSettingsBatch,
    runHealthCheck,
    checkDependencies,
    installDependency,
    installAllDependencies,
    ensureDependency,
    // Sprint 1: Service Preferences & Sync Settings
    getServicePreferences,
    updateServicePreference,
    reorderServicePriorities,
    getSyncSettings,
    updateSyncSettings,
    getServiceSyncSettings,
    updateServiceSyncSettings,
    // Sprint 2: Downloads + File Settings
    getServicePreferredAccounts,
    setServicePreferredAccount,
    getQualityPreferences,
    updateQualityPreference,
    getFolderSettings,
    updateFolderSettings,
    previewFolderPath,
    getAudioProcessingSettings,
    updateAudioProcessingSettings,
    getCrossfadeSettings,
    setCrossfadeSettings,
    getPlaybackGainSettings,
    setPlaybackGainSettings,
    getPlayerEqSettings,
    setPlayerEqSettings,
    getDownloadSettings,
    getUnifiedDownloadSettings,
    getEffectiveDownloadPreferences,
    deriveStagingRoot,
    determinePathStatus,
    saveDownloadSettings,
    updateFallbackAction,
    setMaxConcurrentDownloads,
    getDefaultTempPath,
    validateDirectoryPath,
    // Sprint 3: Lyrics Tab + Settings
    getLyricsProviders,
    updateLyricsProvider,
    reorderLyricsProviders,
    getLyricsConfig,
    updateLyricsConfig,
    testLyricsProvider,
    // Sprint 14: Metadata & Tags Settings
    getMetadataPreferences,
    updateMetadataPreferences,
    // Sprint 5: Advanced Settings & Polish
    getAdvancedSettings,
    updateAdvancedSettings,
    vacuumDatabase,
    runDiagnostics,
    resetToDefaults,
    getLastfmApiKeyStatus,
    setLastfmApiKey,
    // S203: Global max quality ceiling
    getGlobalMaxQuality,
    setGlobalMaxQuality,
    getAvailableQualitiesForService,
    // ADR-0032: Animated & static cover coexistence
    ANIMATED_COVER_COEXISTENCE_KEY,
    normalizeAnimatedCoverCoexistence,
    getAnimatedCoverCoexistence,
    saveAnimatedCoverCoexistence,
};

// ==============================================
// SPRINT 5: ADVANCED SETTINGS & POLISH API
// ==============================================

import type {
    AdvancedSettings,
    DiagnosticResult,
} from './types';

/**
 * Get advanced application settings
 */
export async function getAdvancedSettings(): Promise<AdvancedSettings> {
    return invokeCommand<AdvancedSettings>('get_advanced_settings');
}

/**
 * Update advanced application settings
 */
export async function updateAdvancedSettings(settings: AdvancedSettings): Promise<AdvancedSettings> {
    return trackSave(invokeCommand<AdvancedSettings>('update_advanced_settings', { settings }));
}

/**
 * Vacuum the database to reclaim space
 */
export async function vacuumDatabase(): Promise<string> {
    return invokeCommand<string>('vacuum_database');
}

/**
 * Run system diagnostics
 */
export async function runDiagnostics(): Promise<DiagnosticResult[]> {
    return invokeCommand<DiagnosticResult[]>('run_diagnostics');
}

/**
 * Reset settings to defaults
 */
export async function resetToDefaults(settingsType: string): Promise<string> {
    const message = await invokeCommand<string>('reset_to_defaults', { settingsType });
    // Restablecer todo devuelve también los pesos de la puntuación (#886).
    if (settingsType === 'all') invalidateLibraryPages('metadata');
    return message;
}

// ==============================================
// SPRINT 14: METADATA PREFERENCES API
// ==============================================

/**
 * Get metadata preferences
 */
export async function getMetadataPreferences(): Promise<MetadataPreferences> {
    return invokeCommand<MetadataPreferences>('get_metadata_preferences');
}

/**
 * Update metadata preferences
 */
export async function updateMetadataPreferences(
    settings: MetadataPreferences
): Promise<MetadataPreferences> {
    const updated = await trackSave(
        invokeCommand<MetadataPreferences>('update_metadata_preferences', { settings })
    );
    // Los pesos cambian la puntuación que devuelve `query_library` (#886).
    invalidateLibraryPages('metadata');
    return updated;
}

// ==============================================
// S200: LAST.FM API KEY (settings KV, plain — client identifier)
// ==============================================

export interface LastfmKeyStatus {
    configured: boolean;
    masked: string | null;
    source: 'settings' | 'env' | 'none';
}

export async function getLastfmApiKeyStatus(): Promise<LastfmKeyStatus> {
    return invokeCommand<LastfmKeyStatus>('get_lastfm_api_key_status');
}

export async function setLastfmApiKey(apiKey: string): Promise<void> {
    return trackSave(invokeCommand<void>('set_lastfm_api_key', { apiKey }));
}

export interface LastfmScrobbleStatus {
    enabled: boolean;
    apiKeyConfigured: boolean;
    apiKeyMasked: string | null;
    apiSecretConfigured: boolean;
    apiSecretMasked: string | null;
    sessionConfigured: boolean;
    username: string | null;
    authPaused: boolean;
    pendingCount: number;
}

export interface ListenBrainzScrobbleStatus {
    enabled: boolean;
    tokenConfigured: boolean;
    tokenMasked: string | null;
    username: string | null;
    authPaused: boolean;
    pendingCount: number;
}

export interface ScrobbleStatus {
    lastfm: LastfmScrobbleStatus;
    listenbrainz: ListenBrainzScrobbleStatus;
}

export interface LastfmAuthStart {
    token: string;
    authUrl: string;
}

export async function getScrobbleStatus(): Promise<ScrobbleStatus> {
    return invokeCommand<ScrobbleStatus>('get_scrobble_status');
}

export async function setScrobbleEnabled(
    provider: 'lastfm' | 'listenbrainz',
    enabled: boolean
): Promise<ScrobbleStatus> {
    return trackSave(invokeCommand<ScrobbleStatus>('set_scrobble_enabled', { provider, enabled }));
}

export async function setLastfmApiSecret(apiSecret: string): Promise<void> {
    return trackSave(invokeCommand<void>('set_lastfm_api_secret', { apiSecret }));
}

export async function startLastfmAuth(): Promise<LastfmAuthStart> {
    return invokeCommand<LastfmAuthStart>('start_lastfm_auth');
}

export async function completeLastfmAuth(token: string): Promise<ScrobbleStatus> {
    return trackSave(invokeCommand<ScrobbleStatus>('complete_lastfm_auth', { token }));
}

export async function disconnectLastfm(): Promise<ScrobbleStatus> {
    return trackSave(invokeCommand<ScrobbleStatus>('disconnect_lastfm'));
}

export async function validateAndSaveListenBrainzToken(token: string): Promise<ScrobbleStatus> {
    return trackSave(invokeCommand<ScrobbleStatus>('validate_and_save_listenbrainz_token', { token }));
}

export async function disconnectListenBrainz(): Promise<ScrobbleStatus> {
    return trackSave(invokeCommand<ScrobbleStatus>('disconnect_listenbrainz'));
}

export async function retryScrobbleQueue(
    provider: 'lastfm' | 'listenbrainz'
): Promise<ScrobbleStatus> {
    return invokeCommand<ScrobbleStatus>('retry_scrobble_queue', { provider });
}

export async function clearScrobbleQueue(
    provider: 'lastfm' | 'listenbrainz'
): Promise<ScrobbleStatus> {
    return trackSave(invokeCommand<ScrobbleStatus>('clear_scrobble_queue', { provider }));
}

// ==============================================
// S203: GLOBAL MAX QUALITY CEILING (settings KV `global_max_quality`)
// ==============================================
//
// Single download-quality ceiling enforced by the Rust worker when it resolves
// every DownloadRequest: effective = min(global, per-service quality_preferences
// row), ordering any < high < lossless < hires. Types are colocated here because
// api/types.ts is out of bounds for this sprint.

export type GlobalMaxQuality = 'any' | 'hires' | 'lossless' | 'high';

export const GLOBAL_MAX_QUALITY_KEY = 'global_max_quality';

/** Canonical values accepted by the backend `set_global_max_quality` command. */
export const GLOBAL_MAX_QUALITY_VALUES: readonly GlobalMaxQuality[] = ['any', 'hires', 'lossless', 'high'];

function canonicalizeGlobalMaxQuality(raw: unknown): GlobalMaxQuality {
    const value = typeof raw === 'string' ? raw.trim().toLowerCase() : '';
    if ((GLOBAL_MAX_QUALITY_VALUES as readonly string[]).includes(value)) {
        return value as GlobalMaxQuality;
    }
    // Unknown / legacy spellings fail open to 'any' (= no ceiling), mirroring
    // canonical_global_max_quality on the Rust side.
    return 'any';
}

/**
 * Calidad que pide una descarga con «Default · Follow Settings»: el techo
 * global del usuario; el worker la recorta por servicio (S203). Única fuente
 * para todas las vistas (P-09, D-30): ninguna fija `hires` a mano.
 */
export async function defaultDownloadQuality(): Promise<string> {
    return downloadQualityLabelForCaps(await getGlobalMaxQuality());
}

/**
 * Read the global download-quality ceiling.
 * Primary path is the dedicated IPC command; falls back to the generic KV row
 * (same key) on builds where that command is not registered yet.
 */
export async function getGlobalMaxQuality(): Promise<GlobalMaxQuality> {
    try {
        const v = await invokeCommand<string>('get_global_max_quality');
        return canonicalizeGlobalMaxQuality(v);
    } catch {
        try {
            const kv = await getSettingsByKeys([GLOBAL_MAX_QUALITY_KEY]);
            return canonicalizeGlobalMaxQuality(kv?.[GLOBAL_MAX_QUALITY_KEY]);
        } catch {
            return 'any';
        }
    }
}

/**
 * Persist the global download-quality ceiling (canonical vocabulary only).
 * Throws for non-canonical values; falls back to the generic KV write when the
 * dedicated command is not registered yet.
 */
export async function setGlobalMaxQuality(value: GlobalMaxQuality): Promise<void> {
    if (!(GLOBAL_MAX_QUALITY_VALUES as readonly string[]).includes(value)) {
        throw new Error(`Invalid global_max_quality '${value}': expected one of ${GLOBAL_MAX_QUALITY_VALUES.join('|')}`);
    }
    try {
        await trackSave(invokeCommand<string>('set_global_max_quality', { value }));
    } catch (err) {
        console.warn('[settings] set_global_max_quality unavailable, writing generic KV row:', err);
        await saveSetting(GLOBAL_MAX_QUALITY_KEY, value);
    }
}

/**
 * AQ-05: maximal quality that a specific service can actually deliver, read
 * from `services.max_quality`. Used to restrict each per-service quality
 * selector so the UI cannot ask for more than the service offers.
 */
export async function getAvailableQualitiesForService(serviceName: string): Promise<string[]> {
    return invokeCommand<string[]>('get_available_qualities_for_service', { serviceName });
}

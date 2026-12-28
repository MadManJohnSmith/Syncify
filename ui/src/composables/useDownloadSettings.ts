// useDownloadSettings.ts - Manages Sprint 2 download and file settings
// Integrates with backend database via Tauri commands

import { reactive, ref, computed } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import {
    settingsApi,
    type PathValidationResult,
    type PathStatus,
    type DownloadSettingsDto,
    type EffectiveDownloadPreferences,
    clampCrossfadeSeconds,
    deriveStagingRoot,
    determinePathStatus,
    normalizeFallbackAction,
    normalizeServiceQuality
} from '@/api/settings'
import { playerListOutputDevices, playerSetOutputDevice } from '@/api/player'
import { formatActionError } from '@/composables/useActionError'
import { useEventBus } from '@/composables/useEventBus'
import type {
    QualityPreference,
    FolderSettings,
    AudioProcessingSettings,
    AudioOutputDevicesState,
    CrossfadeSettings,
    PlaybackGainSettings,
    PlayerEqBand,
    PlayerEqSettings,
} from '@/api/types'

/** D-25: el único rango de descargas en paralelo de la app. */
export const DOWNLOAD_CONCURRENCY = { min: 1, max: 10 } as const

// Singleton reactive state
const isLoading = ref(true)
const error = ref<string | null>(null)
const isUpdatingGlobalQuality = ref(false)

// Unified DownloadSettingsDto state (Single Source of Truth)
const downloadDto = reactive<DownloadSettingsDto>({
    library_root: '',
    staging_root: '',
    path_status: 'valid',
    free_space_bytes: null,
})

// Last known valid library root
const lastValidLibraryRoot = ref<string>('')

// Quality preferences by service
const qualityPreferences = ref<QualityPreference[]>([])

// Folder settings (singleton)
const folderSettings = reactive<FolderSettings>({
    id: 1,
    base_folder: '',
    folder_template: '{AlbumArtist}/{Album}',
    file_template: '{TrackNumber:pad2} - {Title}',
    artist_separator: ', ',
    replace_spaces_with: null,
    max_path_length: 255,
    fallback_action: 'try_next',
})

// Audio processing settings (singleton)
const audioProcessingSettings = reactive<AudioProcessingSettings>({
    id: 1,
    replay_gain_mode: 'off',
    target_loudness_lufs: -14.0,
    transcode_enabled: false,
    transcode_format: 'mp3',
    transcode_bitrate: 320,
    keep_original_after_transcode: true,
    embed_lyrics: true,
    embed_artwork: true,
    artwork_max_size: 1200,
})

// Crossfade setting (P06b, #414): 0 s = gapless.
const crossfadeSettings = reactive<CrossfadeSettings>({
    seconds: 0,
})

// Playback gain setting (P07b, #415): separada del etiquetado de descarga.
const playbackGainSettings = reactive<PlaybackGainSettings>({
    mode: 'off',
    target_lufs: -18,
})

// Player equalizer (P09b, #428): lista de bandas; vacía = plano.
const playerEqSettings = reactive<PlayerEqSettings>({
    bands: [],
})

// Audio output device state (shared-mode sink selection + fallback status).
const audioOutputState = reactive<AudioOutputDevicesState>({
    devices: [],
    selected_device_id: null,
    active_device_id: null,
    active_device_name: null,
    using_default: true,
    fallback_reason: null,
})
const isLoadingOutputDevices = ref(false)
const isSwitchingOutputDevice = ref(false)
const outputDeviceError = ref<string | null>(null)

function applyAudioOutputState(next: AudioOutputDevicesState) {
    audioOutputState.devices = Array.isArray(next.devices) ? next.devices.map((d) => ({ ...d })) : []
    audioOutputState.selected_device_id = next.selected_device_id ?? null
    audioOutputState.active_device_id = next.active_device_id ?? null
    audioOutputState.active_device_name = next.active_device_name ?? null
    audioOutputState.using_default = Boolean(next.using_default)
    audioOutputState.fallback_reason = next.fallback_reason ?? null
}

// General download KV settings (singleton)
// Note: retryCount/retryDelay were retired (#261) — the worker's retry budget
// and backoff come from domain constants, so these settings only lied.
const generalSettings = reactive({
    // Nota: autoDownloadFavorites se retiró (#197, SB02) — el disparador de
    // auto-descarga de favoritos no existe (PLAN A-04).
    concurrentDownloads: '3',
    retryFailed: '3',
    organizeByArtist: true,
    organizeByAlbum: true,
    maxSpeed: 0,
    pauseOnMetered: false,
})

// Computed helper bindings
const libraryRoot = computed({
    get: () => downloadDto.library_root,
    set: (val: string) => {
        downloadDto.library_root = val
        downloadDto.staging_root = deriveStagingRoot(val)
        folderSettings.base_folder = val
    }
})

// downloadPath alias for backward compatibility
const downloadPath = computed({
    get: () => downloadDto.library_root,
    set: (val: string) => {
        libraryRoot.value = val
    }
})

// temporaryPath alias for staging root
const temporaryPath = computed({
    get: () => downloadDto.staging_root,
    set: (val: string) => {
        downloadDto.staging_root = val
    }
})

const concurrentDownloads = computed({
    get: () => parseInt(generalSettings.concurrentDownloads, 10) || 3,
    set: (val: number) => {
        generalSettings.concurrentDownloads = val.toString()
    }
})

const fallbackAction = computed({
    get: () => folderSettings.fallback_action || 'try_next',
    set: (val: string) => {
        folderSettings.fallback_action = normalizeFallbackAction(val)
    }
})

/**
 * Validate path status and update free space bytes in downloadDto
 */
async function validateAndRefreshPath(path: string): Promise<PathValidationResult> {
    if (!path || !path.trim()) {
        downloadDto.path_status = 'missing'
        downloadDto.free_space_bytes = null
        return {
            valid: false,
            exists: false,
            is_dir: false,
            is_writable: false,
            available_bytes: 0,
            drive_mounted: false,
            canonical_path: '',
            error_message: 'Path is required',
        }
    }

    try {
        const validation = await settingsApi.validateDirectoryPath(path)
        if (validation) {
            const status = determinePathStatus(validation)
            downloadDto.path_status = status
            downloadDto.free_space_bytes = validation.available_bytes ?? null

            if (status === 'valid') {
                lastValidLibraryRoot.value = path
            }
            return validation
        }
    } catch (err: any) {
        // TASK-10: Never fallback to valid on validation error or failure
        downloadDto.path_status = 'unavailable'
        return {
            valid: false,
            exists: false,
            is_dir: false,
            is_writable: false,
            available_bytes: 0,
            drive_mounted: false,
            canonical_path: path,
            error_message: err?.message || 'Directory validation failed',
        }
    }

    // TASK-10: Never fallback to valid when validation returns no result
    downloadDto.path_status = 'unavailable'
    return {
        valid: false,
        exists: false,
        is_dir: false,
        is_writable: false,
        available_bytes: 0,
        drive_mounted: false,
        canonical_path: path,
        error_message: 'Directory validation returned no result',
    }
}

// Load all settings from backend
//
// The module-level reactive state is shared by every consumer: `SettingsView`
// calls this on mount, and so do several settings tabs, each with its own
// hand-rolled "is it already loaded?" guard. When those mounts overlap, the
// same IPC fan-out (`get_effective_download_preferences`,
// `get_unified_download_settings`, `get_download_settings`, ...) ran more than
// once for a single screen.
//
// Concurrent callers now share one in-flight promise instead of starting a
// second copy. A caller that arrives *after* a load has finished still performs
// a full re-read, so no cached snapshot is ever served and the legacy
// KV -> unified -> default fallback chain below is untouched: it resolves older
// configurations and was never the source of the duplication.
let inflightLoad: Promise<void> | null = null

async function loadFromBackend() {
    if (inflightLoad) return inflightLoad

    isLoading.value = true
    const run = loadFromBackendInner().finally(() => {
        isLoading.value = false
        inflightLoad = null
    })
    inflightLoad = run
    return run
}

async function loadFromBackendInner() {
    error.value = null
    try {
        // Try loading canonical effective preferences first
        try {
            const effective = await settingsApi.getEffectiveDownloadPreferences()
            if (effective) {
                qualityPreferences.value = effective.serviceQualities || []
                folderSettings.base_folder = effective.downloadPath
                folderSettings.folder_template = effective.folderTemplate
                folderSettings.file_template = effective.fileTemplate
                folderSettings.artist_separator = effective.artistSeparator
                folderSettings.replace_spaces_with = effective.replaceSpacesWith
                folderSettings.max_path_length = effective.maxPathLength
                folderSettings.fallback_action = normalizeFallbackAction(effective.fallbackAction)

                downloadDto.library_root = effective.downloadPath
                downloadDto.staging_root = effective.stagingPath
                downloadDto.path_status = (effective.pathStatus as PathStatus) || 'valid'
                downloadDto.free_space_bytes = effective.freeSpaceBytes

                generalSettings.concurrentDownloads = effective.maxConcurrentDownloads.toString()
                generalSettings.retryFailed = effective.maxRetries.toString()

                if (effective.downloadPath) {
                    lastValidLibraryRoot.value = effective.downloadPath
                }

                // Also load auxiliary singleton tables
                const [audio, crossfade, playbackGain, playerEq, outputDevices] = await Promise.all([
                    settingsApi.getAudioProcessingSettings().catch(() => null),
                    settingsApi.getCrossfadeSettings().catch(() => null),
                    settingsApi.getPlaybackGainSettings().catch(() => null),
                    settingsApi.getPlayerEqSettings().catch(() => null),
                    playerListOutputDevices().catch(() => null),
                ])
                if (audio) Object.assign(audioProcessingSettings, audio)
                if (crossfade) crossfadeSettings.seconds = crossfade.seconds
                if (playbackGain) Object.assign(playbackGainSettings, playbackGain)
                if (playerEq) playerEqSettings.bands = playerEq.bands.map((band) => ({ ...band }))
                if (outputDevices) applyAudioOutputState(outputDevices)

                return
            }
        } catch {
            // Fall back to legacy multi-endpoint loading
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
        ]

        const [quality, folder, audio, generalKV, defaultDownloadPath, unifiedDto, crossfade, playbackGain, playerEq, outputDevices] = await Promise.all([
            settingsApi.getQualityPreferences().catch(() => []),
            settingsApi.getFolderSettings().catch(() => null),
            settingsApi.getAudioProcessingSettings().catch(() => null),
            settingsApi.getSettingsByKeys(generalKeys).catch(() => ({} as Record<string, string>)),
            settingsApi.getDefaultDownloadPath().catch(() => ''),
            settingsApi.getUnifiedDownloadSettings().catch(() => null),
            settingsApi.getCrossfadeSettings().catch(() => null),
            settingsApi.getPlaybackGainSettings().catch(() => null),
            settingsApi.getPlayerEqSettings().catch(() => null),
            playerListOutputDevices().catch(() => null),
        ])

        // Update quality preferences
        qualityPreferences.value = quality || []

        // Update folder settings
        if (folder) {
            Object.assign(folderSettings, folder)
            folderSettings.fallback_action = normalizeFallbackAction(folderSettings.fallback_action)
        }

        // Update audio processing settings
        if (audio) Object.assign(audioProcessingSettings, audio)

        // Update crossfade setting
        if (crossfade) crossfadeSettings.seconds = crossfade.seconds

        // Update playback gain setting
        if (playbackGain) Object.assign(playbackGainSettings, playbackGain)

        if (playerEq) playerEqSettings.bands = playerEq.bands.map((band) => ({ ...band }))

        if (outputDevices) applyAudioOutputState(outputDevices)

        // Update general settings
        const kv = (generalKV || {}) as Record<string, string>
        if (kv.dl_concurrent_downloads) generalSettings.concurrentDownloads = kv.dl_concurrent_downloads
        if (kv.dl_retry_failed) generalSettings.retryFailed = kv.dl_retry_failed

        const configuredDownloadPath = (kv.dl_download_path ?? kv.download_dir ?? '').trim()
        const resolvedLibraryRoot = unifiedDto?.library_root || configuredDownloadPath || folder?.base_folder || defaultDownloadPath || ''
        const resolvedStaging = unifiedDto?.staging_root || (kv.dl_temp_dir ?? kv.temp_dir ?? '').trim() || deriveStagingRoot(resolvedLibraryRoot)

        downloadDto.library_root = resolvedLibraryRoot
        downloadDto.staging_root = resolvedStaging
        if (folder) folderSettings.base_folder = resolvedLibraryRoot

        if (resolvedLibraryRoot) {
            await validateAndRefreshPath(resolvedLibraryRoot)
        } else {
            downloadDto.path_status = 'missing'
            downloadDto.free_space_bytes = null
        }

        if (kv.dl_create_artist_folder) generalSettings.organizeByArtist = kv.dl_create_artist_folder === 'true'
        if (kv.dl_create_album_folder) generalSettings.organizeByAlbum = kv.dl_create_album_folder === 'true'

        console.log('Loaded unified download settings:', {
            library_root: downloadDto.library_root,
            staging_root: downloadDto.staging_root,
            path_status: downloadDto.path_status,
            free_space_bytes: downloadDto.free_space_bytes,
        })
    } catch (e) {
        console.error('Failed to load download settings:', e)
        error.value = String(e)
    }
}

// Save general settings
async function saveGeneralSettings() {
    try {
        const root = downloadDto.library_root
        const staging = downloadDto.staging_root || deriveStagingRoot(root)
        const mapped: Record<string, string> = {
            dl_concurrent_downloads: generalSettings.concurrentDownloads,
            dl_retry_failed: generalSettings.retryFailed,
            dl_download_path: root,
            download_dir: root,
            dl_create_artist_folder: generalSettings.organizeByArtist.toString(),
            dl_create_album_folder: generalSettings.organizeByAlbum.toString(),
        }
        if (staging) {
            mapped.dl_temp_dir = staging
            mapped.temp_dir = staging
        }
        await settingsApi.saveSettingsBatch(mapped)
    } catch (e) {
        console.error('Failed to save general download settings:', e)
        throw e
    }
}

// Set max concurrency (S203) and persist
async function setMaxConcurrent(max: number) {
    const clamped = Math.max(DOWNLOAD_CONCURRENCY.min, Math.min(DOWNLOAD_CONCURRENCY.max, max))
    generalSettings.concurrentDownloads = clamped.toString()
    try {
        await settingsApi.setMaxConcurrentDownloads(clamped)
    } catch (err) {
        console.warn('Failed to set worker live concurrency:', err)
    }
    await settingsApi.saveSetting('dl_concurrent_downloads', clamped.toString())
}

// Update fallback action. Only the two values the worker applies are accepted;
// the retired `prompt` folds into the default `try_next`.
async function updateFallbackAction(action: string) {
    const normalized = normalizeFallbackAction(action)
    folderSettings.fallback_action = normalized
    try {
        const updated = await settingsApi.updateFallbackAction(normalized)
        if (updated) Object.assign(folderSettings, updated)
    } catch (e) {
        console.error('Failed to update fallback action:', e)
        await saveFolderSettings()
    }
}

// Get quality preference for a service
function getQualityForService(serviceName: string): QualityPreference | undefined {
    return qualityPreferences.value.find(
        q => q.service_name.toLowerCase() === serviceName.toLowerCase()
    )
}

// Update quality preference for a service
async function updateQualityForService(
    serviceName: string,
    maxQuality: string,
    preferredFormat: string,
    fallbackQuality: string = 'high',
    fallbackFormat: string = 'mp3'
) {
    try {
        const updated = await settingsApi.updateQualityPreference(
            serviceName,
            maxQuality,
            preferredFormat,
            fallbackQuality,
            fallbackFormat
        )

        const idx = qualityPreferences.value.findIndex(
            q => q.service_name.toLowerCase() === serviceName.toLowerCase()
        )
        if (idx >= 0) {
            qualityPreferences.value[idx] = updated
        } else {
            qualityPreferences.value.push(updated)
        }

        return updated
    } catch (e) {
        console.error(`Failed to update quality for ${serviceName}:`, e)
        throw e
    }
}

// Update global quality preference across all services (TASK-13: sequential, deterministic & atomic)
async function updateGlobalQuality(maxQuality: string, preferredFormat?: string): Promise<boolean> {
    if (isUpdatingGlobalQuality.value) {
        console.warn('updateGlobalQuality: update already in progress, skipping concurrent call')
        return false
    }

    isUpdatingGlobalQuality.value = true
    try {
        const knownServices = ['qobuz', 'tidal', 'spotify', 'deezer', 'apple_music', 'soundcloud']
        const normalizedQuality = normalizeServiceQuality(maxQuality)
        const format = preferredFormat || (normalizedQuality === 'hires' || normalizedQuality === 'lossless' ? 'flac' : 'mp3')
        
        const updatedList: QualityPreference[] = []
        for (const svc of knownServices) {
            const existing = getQualityForService(svc)
            const targetFormat = preferredFormat || existing?.preferred_format || format
            const fallbackQuality = existing?.fallback_quality || 'high'
            const fallbackFormat = existing?.fallback_format || 'mp3'

            const updated = await settingsApi.updateQualityPreference(
                svc,
                normalizedQuality,
                targetFormat,
                fallbackQuality,
                fallbackFormat
            )
            updatedList.push({
                ...updated,
                service_name: updated?.service_name || svc,
            })
        }

        // Atomically update reactive state once at the end to prevent fragmented repaints / intermediate inconsistencies
        const nextPreferences = [...qualityPreferences.value]
        for (const item of updatedList) {
            const idx = nextPreferences.findIndex(
                q => q.service_name.toLowerCase() === item.service_name.toLowerCase()
            )
            if (idx >= 0) {
                nextPreferences[idx] = item
            } else {
                nextPreferences.push(item)
            }
        }
        qualityPreferences.value = nextPreferences

        return true
    } catch (e) {
        console.error('Failed to update global quality:', e)
        throw e
    } finally {
        isUpdatingGlobalQuality.value = false
    }
}

// Validate directory path with backend
async function validateDirectory(path: string): Promise<PathValidationResult> {
    return validateAndRefreshPath(path)
}

// Set library root and validate
async function setLibraryRoot(path: string): Promise<PathValidationResult> {
    const validation = await validateAndRefreshPath(path)
    if (validation.valid) {
        downloadDto.library_root = path
        downloadDto.staging_root = deriveStagingRoot(path)
        folderSettings.base_folder = path
        await Promise.all([
            saveGeneralSettings(),
            saveFolderSettings(),
        ])
    }
    return validation
}

// Browse and choose native download directory via Tauri dialog
async function browseDownloadDirectory(): Promise<string | null> {
    try {
        const selected = await open({
            directory: true,
            multiple: false,
            defaultPath: downloadDto.library_root || undefined,
            title: 'Select Download Directory',
        })

        if (selected && typeof selected === 'string') {
            const validation = await validateAndRefreshPath(selected)
            if (validation.valid) {
                downloadDto.library_root = selected
                downloadDto.staging_root = deriveStagingRoot(selected)
                folderSettings.base_folder = selected
                await Promise.all([
                    saveGeneralSettings(),
                    saveFolderSettings(),
                ])
                return selected
            } else {
                console.warn(`Selected path invalid (${validation.error_message}), retaining last valid: ${lastValidLibraryRoot.value}`)
                // Retain last valid path in library_root
                if (lastValidLibraryRoot.value) {
                    downloadDto.library_root = lastValidLibraryRoot.value
                    downloadDto.staging_root = deriveStagingRoot(lastValidLibraryRoot.value)
                }
                return null
            }
        }
        return null
    } catch (e) {
        console.error('Failed to open directory dialog:', e)
        return null
    }
}

// Browse and choose native temporary staging directory via Tauri dialog
async function browseTemporaryDirectory(): Promise<string | null> {
    try {
        const selected = await open({
            directory: true,
            multiple: false,
            defaultPath: downloadDto.staging_root || undefined,
            title: 'Select Temporary Staging Directory',
        })

        if (selected && typeof selected === 'string') {
            downloadDto.staging_root = selected
            await saveGeneralSettings()
            return selected
        }
        return null
    } catch (e) {
        console.error('Failed to open temporary directory dialog:', e)
        return null
    }
}

// Reset download path to OS-aware default
async function resetDownloadPath(): Promise<string> {
    try {
        const defaultPath = await settingsApi.getDefaultDownloadPath()
        if (defaultPath) {
            downloadDto.library_root = defaultPath
            downloadDto.staging_root = deriveStagingRoot(defaultPath)
            folderSettings.base_folder = defaultPath
            await validateAndRefreshPath(defaultPath)
            await Promise.all([
                saveGeneralSettings(),
                saveFolderSettings(),
            ])
            return defaultPath
        }
        return downloadDto.library_root
    } catch (e) {
        console.error('Failed to reset download path:', e)
        throw e
    }
}

// Reset temporary staging path
async function resetTemporaryPath(): Promise<string> {
    try {
        const derived = deriveStagingRoot(downloadDto.library_root)
        downloadDto.staging_root = derived
        await saveGeneralSettings()
        return derived
    } catch (e) {
        console.error('Failed to reset temporary path:', e)
        throw e
    }
}

// Save folder settings
async function saveFolderSettings() {
    try {
        folderSettings.base_folder = downloadDto.library_root
        const updated = await settingsApi.updateFolderSettings({ ...folderSettings })
        Object.assign(folderSettings, updated)
        return updated
    } catch (e) {
        console.error('Failed to save folder settings:', e)
        throw e
    }
}

// Consolidated save download settings
async function saveDownloadSettings() {
    try {
        await Promise.all([
            saveGeneralSettings(),
            saveFolderSettings(),
        ])
        await loadFromBackend()
    } catch (e) {
        console.error('Failed to save consolidated download settings:', e)
        throw e
    }
}

// Save audio processing settings
async function saveAudioProcessingSettings() {
    try {
        const updated = await settingsApi.updateAudioProcessingSettings({ ...audioProcessingSettings })
        Object.assign(audioProcessingSettings, updated)
        return updated
    } catch (e) {
        console.error('Failed to save audio processing settings:', e)
        throw e
    }
}

// Persist the crossfade setting. The wrapper clamps to 0–12 s; state rolls
// back if the backend rejects the write so the view never shows a value that
// is not in SQLite.
async function setCrossfadeSeconds(seconds: number) {
    const previous = crossfadeSettings.seconds
    const clamped = clampCrossfadeSeconds(seconds)
    crossfadeSettings.seconds = clamped
    try {
        const updated = await settingsApi.setCrossfadeSettings(clamped)
        crossfadeSettings.seconds = updated.seconds
        return updated
    } catch (e) {
        crossfadeSettings.seconds = previous
        console.error('Failed to save crossfade setting:', e)
        throw e
    }
}

// Persist the playback gain setting (P07b, #415). The wrapper normalizes mode
// and target; state rolls back if the backend rejects the write so the view
// never shows a value that is not in SQLite.
async function setPlaybackGainSettings(next: Partial<PlaybackGainSettings>) {
    const previous = { ...playbackGainSettings }
    Object.assign(playbackGainSettings, next)
    try {
        const updated = await settingsApi.setPlaybackGainSettings({ ...playbackGainSettings })
        Object.assign(playbackGainSettings, updated)
        return updated
    } catch (e) {
        Object.assign(playbackGainSettings, previous)
        console.error('Failed to save playback gain setting:', e)
        throw e
    }
}

// Persist the player equalizer (P09b, #428). State rolls back if the backend
// rejects the write so the editor never shows bands that are not in SQLite.
// Las escrituras del EQ van en serie y solo la última toca el estado visible:
// la respuesta de una anterior no puede borrar lo que se editó después.
let eqSaveChain: Promise<unknown> = Promise.resolve()
let eqSaveRequest = 0
let eqSavesInFlight = 0
let eqConfirmedBands: PlayerEqBand[] = []

async function setPlayerEqSettings(next: PlayerEqBand[]) {
    const request = ++eqSaveRequest
    if (eqSavesInFlight === 0) {
        eqConfirmedBands = playerEqSettings.bands.map((band) => ({ ...band }))
    }
    eqSavesInFlight += 1
    playerEqSettings.bands = next.map((band) => ({ ...band }))
    const bands = next.map((band) => ({ ...band }))
    const save = eqSaveChain.then(() => settingsApi.setPlayerEqSettings({ bands }))
    eqSaveChain = save.catch(() => {})
    try {
        const updated = await save
        eqConfirmedBands = updated.bands.map((band) => ({ ...band }))
        if (request === eqSaveRequest) {
            playerEqSettings.bands = updated.bands.map((band) => ({ ...band }))
        }
        return updated
    } catch (e) {
        if (request === eqSaveRequest) {
            playerEqSettings.bands = eqConfirmedBands.map((band) => ({ ...band }))
        }
        console.error('Failed to save player equalizer:', e)
        throw e
    } finally {
        eqSavesInFlight -= 1
    }
}

async function refreshAudioOutputDevices() {
    isLoadingOutputDevices.value = true
    outputDeviceError.value = null
    try {
        const state = await playerListOutputDevices()
        if (state) applyAudioOutputState(state)
        return state
    } catch (e) {
        outputDeviceError.value = formatActionError(e)
        console.error('Failed to refresh audio output devices:', e)
        throw e
    } finally {
        isLoadingOutputDevices.value = false
    }
}

async function setAudioOutputDevice(deviceId: string | null) {
    const previous = audioOutputState.selected_device_id
    const normalized = deviceId && deviceId.trim() ? deviceId.trim() : null
    audioOutputState.selected_device_id = normalized
    isSwitchingOutputDevice.value = true
    outputDeviceError.value = null
    try {
        const updated = await playerSetOutputDevice(normalized)
        if (updated) applyAudioOutputState(updated)
        return updated
    } catch (e) {
        audioOutputState.selected_device_id = previous
        outputDeviceError.value = formatActionError(e)
        console.error('Failed to switch audio output device:', e)
        throw e
    } finally {
        isSwitchingOutputDevice.value = false
    }
}

// Preview folder path for a track
async function previewPath(trackId: number): Promise<string> {
    try {
        return await settingsApi.previewFolderPath(trackId)
    } catch (e) {
        console.error('Failed to preview folder path:', e)
        throw e
    }
}

// Subscribe to sync settings updates to keep concurrency in sync
const eventBus = useEventBus()
eventBus.on<{ globalSettings?: { maxConcurrentDownloads?: number } }>('sync-settings-updated', (payload) => {
    if (payload?.globalSettings?.maxConcurrentDownloads) {
        generalSettings.concurrentDownloads = payload.globalSettings.maxConcurrentDownloads.toString()
    }
})

export function useDownloadSettings() {
    return {
        // State
        isLoading,
        error,
        isUpdatingGlobalQuality,
        downloadDto,
        lastValidLibraryRoot,
        qualityPreferences,
        folderSettings,
        generalSettings,
        temporaryPath,
        audioProcessingSettings,
        audioOutputState,
        isLoadingOutputDevices,
        isSwitchingOutputDevice,
        outputDeviceError,
        crossfadeSettings,
        playbackGainSettings,
        playerEqSettings,

        // Computed
        libraryRoot,
        downloadPath,
        concurrentDownloads,
        fallbackAction,

        // Load
        loadSettings: loadFromBackend,

        // Download Location & General
        validateDirectory,
        setLibraryRoot,
        browseDownloadDirectory,
        browseTemporaryDirectory,
        resetDownloadPath,
        resetTemporaryPath,
        setMaxConcurrent,
        updateFallbackAction,
        saveGeneralSettings,
        saveDownloadSettings,

        // Quality
        getQualityForService,
        updateQualityForService,
        updateGlobalQuality,

        // Folder
        saveFolderSettings,
        previewPath,

        // Audio Processing
        saveAudioProcessingSettings,
        refreshAudioOutputDevices,
        setAudioOutputDevice,
        setCrossfadeSeconds,
        setPlaybackGainSettings,
        setPlayerEqSettings,
    }
}

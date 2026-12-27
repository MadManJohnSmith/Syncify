// useMetadataSettings.ts - Manages Sprint 14 metadata and tagging settings
// Integrates with backend database via Tauri commands

import { reactive, ref } from 'vue'
import { settingsApi } from '@/api/settings'
import type { MetadataPreferences } from '@/api/types'

// Singleton state
const isLoading = ref(true)
const isSaving = ref(false)
const error = ref<string | null>(null)

// Metadata settings (singleton)
const settings = reactive<MetadataPreferences>({
    id: 1,
    enable_musicbrainz: true,
    enable_lastfm: true,
    enable_acoustid: false,
    overwrite_on_reimport: false,
    preserve_custom_tags: true,
    multi_value_separator: ';',
    write_releasetype: true,
    write_label: true,
    // SB03 (#198): fábrica = comportamiento actual del escritor (ver
    // settings_defaults.rs y migración 0105).
    write_work_composer: true,
    write_musicbrainz_ids: true,
    write_download_source: true,
    write_download_date: false,
    write_only_available_on: false,
    write_not_available_streaming: false,
    write_quality_score: false,
    write_lyrics_tags: true,
    write_enriched_tags_to_downloads: true,
    write_enriched_tags_to_external: false,
    weight_album: 1,
    weight_isrc: 1,
    weight_mb_id: 1,
    weight_cover: 1,
    weight_year: 1,
    weight_genre: 1,
})

// Load all settings from backend
async function loadFromBackend() {
    isLoading.value = true
    error.value = null

    try {
        const data = await settingsApi.getMetadataPreferences()
        Object.assign(settings, data)
        stored = { ...settings }
        console.log('useMetadataSettings: loaded', JSON.parse(JSON.stringify(settings)))
    } catch (e) {
        console.error('Failed to load metadata settings:', e)
        error.value = String(e)
    } finally {
        isLoading.value = false
    }
}

// Último valor que la base de datos confirmó, número del guardado en curso y el
// más reciente que confirmó.
let stored: MetadataPreferences | null = null
let saveSeq = 0
let storedSeq = 0

let saveTimer: ReturnType<typeof setTimeout> | null = null

// Save all settings to backend
async function saveToBackend() {
    isSaving.value = true
    error.value = null

    const seq = ++saveSeq
    try {
        const sent = { ...settings }
        const updated = await settingsApi.updateMetadataPreferences(sent)
        // Aunque otro guardado vaya detrás, esto ya está en la base: es a lo
        // que hay que volver si el siguiente falla.
        if (seq > storedSeq) {
            storedSeq = seq
            stored = { ...sent, ...updated }
        }
        // S-13: la respuesta de un guardado antiguo no pisa lo que se cambió después.
        if (seq === saveSeq) {
            Object.assign(settings, updated)
        }
        return updated
    } catch (e) {
        // S-14: el control no se queda mostrando algo que no se guardó.
        if (seq === saveSeq && stored) Object.assign(settings, stored)
        console.error('Failed to save metadata settings:', e)
        error.value = String(e)
        throw e
    } finally {
        isSaving.value = false
    }
}

// Debounced save for high-frequency input (sliders, SC-01)
function saveDebounced(delayMs = 300): Promise<void> {
    if (saveTimer) {
        clearTimeout(saveTimer)
    }
    return new Promise((resolve) => {
        saveTimer = setTimeout(async () => {
            saveTimer = null
            try {
                await saveToBackend()
            } catch {
                // error handled in saveToBackend
            }
            resolve()
        }, delayMs)
    })
}

export function useMetadataSettings() {
    return {
        // State
        isLoading,
        isSaving,
        error,
        settings,

        // Actions
        loadSettings: loadFromBackend,
        saveSettings: saveToBackend,
        saveDebounced,
    }
}

import { ref, reactive } from 'vue'
import { settingsApi } from '@/api/settings'
import { dashboardApi } from '@/api/dashboard'
import type { AdvancedSettings, DiagnosticResult } from '@/api/types'

/**
 * Composable for managing advanced application settings.
 *
 * S-01: una sola instancia por módulo (como useMetadataSettings): la vista y
 * la pestaña comparten lo leído, así que ningún guardado sale con los valores
 * de fábrica de una instancia que nunca cargó.
 */
let instance: ReturnType<typeof createAdvancedSettings> | null = null

export function useAdvancedSettings() {
    instance ??= createAdvancedSettings()
    return instance
}

/** Solo para tests: olvida la instancia compartida. */
export function resetAdvancedSettingsForTests() {
    instance = null
}

function createAdvancedSettings() {
    const isLoading = ref(false)
    const isSaving = ref(false)
    const error = ref<string | null>(null)
    // S-01: hasta leer lo guardado, el estado tiene valores de fábrica; guardar
    // antes de eso pisaba los ajustes reales.
    const loaded = ref(false)

    // Settings state
    const settings = reactive<AdvancedSettings>({
        id: 1,
        // Logging
        log_level: 'info',
        log_to_file: true,
        log_file_max_size_mb: 50,
        log_file_retention_days: 30,
        // Workers
        max_concurrent_downloads: 3,
        max_concurrent_imports: 2,
        worker_timeout_seconds: 300,
        // Cache
        cache_enabled: true,
        cache_max_size_mb: 500,
        cache_ttl_hours: 168,
        // Matching
        fuzzy_match_threshold: 0.85,
        use_acoustic_fingerprinting: true,
        prefer_exact_matches: true,
        // Network
        request_timeout_seconds: 30,
        max_retries: 3,
        retry_delay_seconds: 5,
        use_proxy: false,
        proxy_url: null,
        // Debug
        debug_mode: false,
        verbose_api_logging: false,
    })

    // Diagnostic results
    const diagnostics = ref<DiagnosticResult[]>([])
    const isRunningDiagnostics = ref(false)

    // Load settings from backend
    async function loadSettings() {
        isLoading.value = true
        error.value = null
        try {
            const data = await settingsApi.getAdvancedSettings()
            Object.assign(settings, data)
            loaded.value = true
        } catch (e) {
            error.value = e instanceof Error ? e.message : 'Failed to load settings'
            console.error('Failed to load advanced settings:', e)
        } finally {
            isLoading.value = false
        }
    }

    // Save settings to backend
    async function saveSettings() {
        if (!loaded.value) {
            await loadSettings()
            if (!loaded.value) return
        }
        isSaving.value = true
        error.value = null
        try {
            const updated = await settingsApi.updateAdvancedSettings({ ...settings })
            Object.assign(settings, updated)
        } catch (e) {
            error.value = e instanceof Error ? e.message : 'Failed to save settings'
            console.error('Failed to save advanced settings:', e)
        } finally {
            isSaving.value = false
        }
    }

    // Update a single field and auto-save
    async function updateField<K extends keyof AdvancedSettings>(
        field: K,
        value: AdvancedSettings[K]
    ) {
        if (!loaded.value) {
            await loadSettings()
            if (!loaded.value) return
        }
        (settings as any)[field] = value
        await saveSettings()
    }

    // Vacuum database
    // #885: Vacuum dice si está en curso y si terminó; no se lanza dos veces.
    const isVacuuming = ref(false)
    async function vacuumDatabase(): Promise<boolean> {
        if (isVacuuming.value) return false
        isVacuuming.value = true
        error.value = null
        try {
            await settingsApi.vacuumDatabase()
            return true
        } catch (e) {
            error.value = e instanceof Error ? e.message : 'Failed to vacuum database'
            return false
        } finally {
            isVacuuming.value = false
        }
    }

    // Run diagnostics (#885: una pasada a la vez)
    async function runDiagnostics() {
        if (isRunningDiagnostics.value) return
        error.value = null
        isRunningDiagnostics.value = true
        try {
            diagnostics.value = await settingsApi.runDiagnostics()
        } catch (e) {
            error.value = e instanceof Error ? e.message : 'Failed to run diagnostics'
        } finally {
            isRunningDiagnostics.value = false
        }
    }

    // Batch health check (IN-5: exposed diagnostic capability)
    const batchHealthReport = ref<Record<string, unknown> | null>(null)
    const isRunningBatchHealthCheck = ref(false)
    async function runBatchHealthCheck() {
        error.value = null
        isRunningBatchHealthCheck.value = true
        try {
            batchHealthReport.value = await dashboardApi.runBatchHealthCheck()
        } catch (e) {
            error.value = e instanceof Error ? e.message : 'Failed to run batch health check'
        } finally {
            isRunningBatchHealthCheck.value = false
        }
    }

    // Reset to defaults
    async function resetToDefaults(settingsType: string = 'advanced') {
        try {
            await settingsApi.resetToDefaults(settingsType)
            await loadSettings()
        } catch (e) {
            error.value = e instanceof Error ? e.message : 'Failed to reset settings'
        }
    }

    // Options for UI dropdowns
    const logLevelOptions = [
        { value: 'trace', label: 'Trace' },
        { value: 'debug', label: 'Debug' },
        { value: 'info', label: 'Info' },
        { value: 'warn', label: 'Warning' },
        { value: 'error', label: 'Error' },
    ]

    return {
        // State
        isLoading,
        loaded,
        isSaving,
        error,
        settings,
        diagnostics,
        isRunningDiagnostics,
        isVacuuming,
        batchHealthReport,
        isRunningBatchHealthCheck,
        // Actions
        loadSettings,
        saveSettings,
        updateField,
        vacuumDatabase,
        runDiagnostics,
        runBatchHealthCheck,
        resetToDefaults,
        // Options
        logLevelOptions,
    }
}

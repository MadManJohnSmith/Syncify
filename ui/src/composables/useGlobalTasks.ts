/**
 * Global Tasks Composable
 * 
 * Shared state for tracking all running tasks (downloads, syncs, imports, scans).
 * Used by header progress bar and status dropdown.
 */

import { formatActionError } from './useActionError'
import { ref, computed, readonly } from 'vue'
import { useEventBus, TauriEvents } from './useEventBus'
import { trayApi } from '@/api/tray'
import { syncService } from '@/api/accounts'
import { queueApi } from '@/api/queue'

// Types
export type GlobalTaskType = 'download' | 'sync' | 'import' | 'scan' | 'metadata' | 'lyrics' | 'batch' | 'export'

/**
 * Task types surfaced in the header global progress bar and the StatusBar
 * Background Processes panel. Foreground downloads, scans, and synchronous
 * imports stay excluded (BP-02).
 */
export const BACKGROUND_TASK_TYPES: ReadonlySet<GlobalTaskType> = new Set<GlobalTaskType>([
    'sync',
    'metadata',
    'lyrics',
    'batch',
    'export',
])

export interface GlobalTask {
    id: string
    type: GlobalTaskType
    name: string
    description?: string
    status: 'running' | 'paused' | 'completed' | 'failed' | 'requires_auth'
    progress: number // 0-100
    current?: number
    total?: number
    service?: string
    /** Account of a sync run, so a retry targets the same one. */
    accountId?: number | null
    phase?: string
    importedCount?: number
    favoriteCount?: number
    startedAt: number
    error?: string
    requiresAuth?: boolean
    /** Whether the user can cancel this running task from Background Processes. */
    cancellable?: boolean
    /** True while a cancellation request is in flight. */
    cancelling?: boolean
    /**
     * Who started the task. `'auto'` marks tasks created by autonomous
     * backend loops (the background enrichment worker); the header progress
     * bar ignores them. Undefined is treated as user-initiated.
     */
    origin?: 'user' | 'auto'
}

/** Maximum number of failed download tasks retained in the global tasks Map. */
export const MAX_FAILED_DOWNLOAD_TASKS = 50

interface PendingDownloadProgress {
    progress: number
    description?: string
}

// Global state (singleton pattern)
const tasks = ref<Map<string, GlobalTask>>(new Map())
const cancelHandlers = new Map<string, () => void | Promise<void>>()
const initialized = ref(false)
let unlistenFns: Array<() => void> = []
/** Pending auto-removals of finished tasks. */
const removalTimers = new Set<ReturnType<typeof setTimeout>>()
const pendingDownloadProgress = new Map<string, PendingDownloadProgress>()
let progressFlushHandle: number | ReturnType<typeof setTimeout> | null = null
let progressFlushKind: 'raf' | 'timeout' | null = null

function cancelPendingProgressFlush(): void {
    if (progressFlushHandle !== null) {
        if (progressFlushKind === 'raf' && typeof cancelAnimationFrame === 'function') {
            cancelAnimationFrame(progressFlushHandle as number)
        } else {
            clearTimeout(progressFlushHandle as ReturnType<typeof setTimeout>)
        }
        progressFlushHandle = null
        progressFlushKind = null
    }
    pendingDownloadProgress.clear()
}

function flushPendingDownloadProgress(): void {
    progressFlushHandle = null
    progressFlushKind = null
    if (pendingDownloadProgress.size === 0) return

    const batch = Array.from(pendingDownloadProgress.entries())
    pendingDownloadProgress.clear()

    let next: Map<string, GlobalTask> | null = null
    for (const [id, update] of batch) {
        const current = (next ?? tasks.value).get(id)
        if (!current || (current.status !== 'running' && current.status !== 'paused')) {
            continue
        }
        const clampedProgress = Math.min(100, Math.max(0, update.progress))
        const nextDesc = update.description !== undefined ? update.description : current.description
        if (current.progress === clampedProgress && current.description === nextDesc) {
            continue
        }
        if (!next) {
            next = new Map(tasks.value)
        }
        next.set(id, {
            ...current,
            progress: clampedProgress,
            ...(update.description !== undefined && { description: update.description }),
        })
    }

    if (next) {
        tasks.value = next
    }
}

function scheduleDownloadProgressFlush(): void {
    if (progressFlushHandle !== null) return
    if (typeof requestAnimationFrame === 'function') {
        progressFlushKind = 'raf'
        progressFlushHandle = requestAnimationFrame(() => flushPendingDownloadProgress())
    } else {
        progressFlushKind = 'timeout'
        progressFlushHandle = setTimeout(() => flushPendingDownloadProgress(), 16)
    }
}

function enqueueDownloadProgress(id: string, progress: number, description?: string): void {
    pendingDownloadProgress.set(id, { progress, description })
    scheduleDownloadProgressFlush()
}

function pruneExcessFailedDownloads(map: Map<string, GlobalTask>): void {
    let failedDownloadCount = 0
    for (const task of map.values()) {
        if (task.type === 'download' && task.status === 'failed') {
            failedDownloadCount += 1
        }
    }
    let toEvict = failedDownloadCount - MAX_FAILED_DOWNLOAD_TASKS
    if (toEvict <= 0) return

    for (const [id, task] of map) {
        if (toEvict <= 0) break
        if (task.type === 'download' && task.status === 'failed') {
            map.delete(id)
            toEvict -= 1
        }
    }
}

/**
 * Format a service ID into a friendly display name
 */
/**
 * C-24: el único formateador de nombres de servicio. Acepta el nombre crudo de
 * la base («apple_music», «qobuz», «Apple Music») y devuelve el nombre de marca.
 */
export function formatServiceName(serviceStr: string): string {
    const s = (serviceStr || '').trim().toLowerCase().replace(/[\s-]+/g, '_')
    if (!s) return ''
    if (s === 'spotify') return 'Spotify'
    if (s === 'qobuz') return 'Qobuz'
    if (s === 'tidal') return 'Tidal'
    if (s === 'deezer') return 'Deezer'
    if (s === 'soundcloud') return 'SoundCloud'
    if (s === 'apple' || s === 'apple_music' || s === 'applemusic') return 'Apple Music'
    if (s === 'musicbrainz') return 'MusicBrainz'
    if (s === 'lastfm' || s === 'last_fm' || s === 'last.fm') return 'Last.fm'
    if (s === 'youtube' || s === 'youtube_music') return s === 'youtube' ? 'YouTube' : 'YouTube Music'
    if (s === 'amazon' || s === 'amazon_music') return 'Amazon Music'
    if (s === 'local') return 'Local'
    return s.split('_').filter(Boolean).map(part => part.charAt(0).toUpperCase() + part.slice(1)).join(' ')
}

/**
 * Parse service name and sub-phase from compound strings (e.g. 'tidal_albums' -> root: 'tidal', phase: 'Albums')
 */
export function parseServiceAndPhase(
    serviceStr: string,
    explicitPhase?: string
): { rawService: string; rootService: string; phase: string; formattedName: string } {
    const raw = (serviceStr || '').trim().toLowerCase()
    let root = raw
    let phase = explicitPhase || ''

    const knownServices = ['spotify', 'qobuz', 'tidal', 'deezer', 'soundcloud', 'apple_music', 'apple']
    
    for (const s of knownServices) {
        if (raw === s) {
            root = s === 'apple' ? 'apple_music' : s
            break
        }
        if (raw.startsWith(s + '_')) {
            root = s === 'apple' ? 'apple_music' : s
            if (!phase) {
                phase = raw.slice(s.length + 1)
            }
            break
        }
    }

    // Capitalize phase nicely for display e.g. "playlists" -> "Playlists", "favorite_albums" -> "Favorite Albums"
    const formattedPhase = phase
        ? phase.split('_').map(w => w.charAt(0).toUpperCase() + w.slice(1)).join(' ')
        : 'Library'

    return {
        rawService: raw,
        rootService: root,
        phase: formattedPhase,
        formattedName: formatServiceName(root),
    }
}

/**
 * Generate unique task ID (case-insensitive for service names and maps subphases to parent sync task)
 */
export function generateTaskId(type: string, subId?: string | number): string {
    if (type === 'sync' && typeof subId === 'string') {
        const { rootService } = parseServiceAndPhase(subId)
        return `sync-${rootService}`
    }
    const normalizedSub = typeof subId === 'string' ? subId.toLowerCase() : subId
    return `${type}-${normalizedSub || Date.now()}`
}

/**
 * Reset all global tasks state (primarily for tests)
 */
export function resetGlobalTasks(): void {
    cancelPendingProgressFlush()
    removalTimers.forEach(clearTimeout)
    removalTimers.clear()
    tasks.value = new Map()
    cancelHandlers.clear()
    unlistenFns.forEach(fn => fn())
    unlistenFns = []
    initialized.value = false
}

/**
 * Composable for global task management
 */
export function useGlobalTasks() {
    const eventBus = useEventBus()

    // Computed
    const activeTasks = computed(() =>
        Array.from(tasks.value.values()).filter(t => t.status === 'running' || t.status === 'paused')
    )

    const allTasks = computed(() => Array.from(tasks.value.values()))

    const hasActiveTasks = computed(() => activeTasks.value.length > 0)

    const activeTaskCount = computed(() => activeTasks.value.length)

    const overallProgress = computed(() => {
        const active = activeTasks.value
        if (active.length === 0) return 0
        const totalProgress = active.reduce((sum, task) => sum + task.progress, 0)
        return Math.round(totalProgress / active.length)
    })

    // Overall progress weighted by the real size of each task. A plain mean of
    // percentages lets a 3-track sync at 100% sink a 1000-track download at
    // 2%, and shows "50%" when half the work is genuinely done. Tasks with no
    // declared total (indeterminate phases) weigh as the average of the ones
    // that do, so they still count instead of resetting everything to zero.
    const aggregateProgress = computed(() => {
        const active = activeTasks.value
        if (active.length === 0) return 0
        const declaredTotals = active
            .map(t => t.total ?? 0)
            .filter(t => t > 0)
        const referenceTotal = declaredTotals.length > 0
            ? declaredTotals.reduce((a, b) => a + b, 0) / declaredTotals.length
            : 1

        let weighted = 0
        let totalWeight = 0
        for (const task of active) {
            const progress = Math.min(100, Math.max(0, task.progress ?? 0))
            const weight = (task.total ?? 0) > 0 ? (task.total as number) : referenceTotal
            weighted += progress * weight
            totalWeight += weight
        }
        if (totalWeight <= 0) return 0
        return Math.min(100, Math.max(0, Math.round(weighted / totalWeight)))
    })

    // If no active task declares a total, the bar cannot be determinate (and
    // freezing it at 0% would be worse than an indeterminate animation).
    const hasDeterminateProgress = computed(() =>
        activeTasks.value.some(t => (t.total ?? 0) > 0)
    )

    const isAnyDownloading = computed(() =>
        activeTasks.value.some(t => t.type === 'download' && t.status === 'running')
    )

    const downloadingCount = computed(() =>
        activeTasks.value.filter(t => t.type === 'download' && t.status === 'running').length
    )

    // Mirror the download activity into the tray menu/tooltip (IN-5): the tray
    // only reflects app state through update_tray_status / update_tray_icon.
    let lastTrayDownloadCount = -1
    function syncTrayDownloadState(): void {
        const count = downloadingCount.value
        if (count === lastTrayDownloadCount) return
        lastTrayDownloadCount = count
        trayApi.updateTrayStatus(count > 0, count).catch(() => { /* tray IPC unavailable */ })
        trayApi.updateTrayIcon(count > 0 ? 'downloading' : 'default').catch(() => { /* tray IPC unavailable */ })
    }

    // Actions
    function addTask(
        task: Omit<GlobalTask, 'startedAt'>,
        options?: { onCancel?: () => void | Promise<void> }
    ): string {
        const hasCancel = typeof options?.onCancel === 'function'
        if (hasCancel && options?.onCancel) {
            cancelHandlers.set(task.id, options.onCancel)
        } else {
            cancelHandlers.delete(task.id)
        }
        const fullTask: GlobalTask = {
            ...task,
            ...(hasCancel && { cancellable: true, cancelling: false }),
            startedAt: Date.now()
        }
        const next = new Map(tasks.value)
        next.set(task.id, fullTask)
        tasks.value = next
        syncTrayDownloadState()
        return task.id
    }

    async function cancelTask(id: string): Promise<boolean> {
        const task = tasks.value.get(id)
        const handler = cancelHandlers.get(id)
        if (!task || !handler || task.cancelling || (task.status !== 'running' && task.status !== 'paused')) {
            return false
        }
        updateTask(id, { cancelling: true, description: 'Cancelling...' })
        try {
            await handler()
            return true
        } catch (error) {
            updateTask(id, { cancelling: false, error: errorText(error) })
            return false
        }
    }

    function updateTask(id: string, updates: Partial<GlobalTask>): void {
        const task = tasks.value.get(id)
        if (task) {
            const next = new Map(tasks.value)
            next.set(id, { ...task, ...updates })
            tasks.value = next
            syncTrayDownloadState()
        }
    }

    function updateTaskProgress(
        id: string,
        progress: number,
        current?: number,
        total?: number,
        description?: string
    ): void {
        const task = tasks.value.get(id)
        if (task) {
            const next = new Map(tasks.value)
            next.set(id, {
                ...task,
                progress: Math.min(100, Math.max(0, progress)),
                ...(current !== undefined && { current }),
                ...(total !== undefined && { total }),
                ...(description !== undefined && { description }),
            })
            tasks.value = next
        }
    }

    function completeTask(
        id: string,
        success: boolean = true,
        error?: string,
        options?: {
            requiresAuth?: boolean
            imported?: number
            favorites?: number
            message?: string
        }
    ): void {
        const task = tasks.value.get(id)
        cancelHandlers.delete(id)
        // X-31: a cancel is the user's choice, not a failure.
        if (task && !success && /^cancell?ed\b/i.test(error ?? '')) {
            removeTask(id)
            return
        }
        if (task) {
            // Sync callers always pass an explicit `requiresAuth` flag; trust
            // it instead of re-classifying error text. A provider item ID that
            // happens to contain "401" must not turn a partial sync into a
            // reconnect prompt. Legacy callers (downloads) keep the fallback.
            const hasStructuredAuth =
                options !== undefined && Object.prototype.hasOwnProperty.call(options, 'requiresAuth')
            const isAuth = hasStructuredAuth
                ? !!options?.requiresAuth
                : !!(error && (
                    error.includes('RequiresAuth') ||
                    error.includes('401') ||
                    error.includes('authentication required') ||
                    error.includes('credentials invalid') ||
                    error.includes('Session expired')
                ))

            const status: GlobalTask['status'] = isAuth
                ? 'requires_auth'
                : (success ? 'completed' : 'failed')

            const pendingProgress = pendingDownloadProgress.get(id)
            pendingDownloadProgress.delete(id)

            const next = new Map(tasks.value)
            const updatedTask: GlobalTask = {
                ...task,
                status,
                progress: success ? 100 : (pendingProgress?.progress ?? task.progress),
                error,
                requiresAuth: !!isAuth,
                ...(options?.imported !== undefined && { importedCount: options.imported }),
                ...(options?.favorites !== undefined && { favoriteCount: options.favorites }),
                ...(options?.message && { description: options.message }),
            }
            if (task.type === 'download' && status === 'failed') {
                // Move newest failed download to tail so oldest failed downloads evict first
                next.delete(id)
                next.set(id, updatedTask)
                pruneExcessFailedDownloads(next)
            } else {
                next.set(id, updatedTask)
            }
            tasks.value = next

            // Auto-remove successful tasks after 3 seconds
            if (success) {
                const timer = setTimeout(() => {
                    removalTimers.delete(timer)
                    // Only remove if it hasn't been re-started
                    const current = tasks.value.get(id)
                    if (current && current.status === 'completed') {
                        removeTask(id)
                    }
                }, 3000)
                removalTimers.add(timer)
            }
        }
        syncTrayDownloadState()
    }

    function removeTask(id: string): void {
        pendingDownloadProgress.delete(id)
        cancelHandlers.delete(id)
        const next = new Map(tasks.value)
        next.delete(id)
        tasks.value = next
        syncTrayDownloadState()
    }

    function pauseTask(id: string): void {
        updateTask(id, { status: 'paused' })
    }

    function resumeTask(id: string): void {
        updateTask(id, { status: 'running' })
    }

    function clearCompleted(): void {
        const next = new Map(tasks.value)
        for (const [id, task] of next) {
            if (task.status === 'completed') {
                next.delete(id)
            }
        }
        tasks.value = next
    }

    function clearFailed(): void {
        const next = new Map(tasks.value)
        for (const [id, task] of next) {
            if (task.status === 'failed' || task.status === 'requires_auth') {
                next.delete(id)
            }
        }
        tasks.value = next
    }

    /**
     * X-31: runs a failed task again. Returns false when it cannot be retried
     * from here (sign-in required, or a kind with no retry command).
     */
    async function retryTask(id: string): Promise<boolean> {
        const task = tasks.value.get(id)
        // A run that needs sign-in is not retried: it would only fail again.
        if (!task || task.status !== 'failed' || task.requiresAuth) return false

        if (task.type === 'download') {
            const queueId = Number(id.slice('download-'.length))
            if (!Number.isInteger(queueId)) return false
            try {
                await queueApi.retryItem(queueId)
            } catch (error) {
                updateTask(id, { error: errorText(error) })
                return false
            }
            removeTask(id)
            return true
        }

        if (task.type === 'sync') {
            const service = id.slice('sync-'.length)
            startSyncTask(service, undefined, task.accountId)
            try {
                const result = await syncService(service, task.accountId)
                if (tasks.value.get(id)?.status === 'running') {
                    const failed = result?.success === false
                    const reason = failed ? result.errors?.join('; ') || 'Sync failed' : undefined
                    completeSyncTask(service, !failed, {
                        error: reason,
                        // Only the backend's own marker: a provider ID with «401» is not sign-in.
                        requiresAuth: !!reason?.includes('RequiresAuth'),
                    })
                }
                return result?.success !== false
            } catch (error) {
                const message = errorText(error)
                failSyncTask(service, message, message.includes('RequiresAuth'))
                return false
            }
        }

        return false
    }

    function errorText(error: unknown): string {
        return formatActionError(error)
    }

    // Helper to create common task types
    function startDownloadTask(trackName: string, queueId: number, service?: string): string {
        return addTask({
            id: generateTaskId('download', queueId),
            type: 'download',
            name: `Downloading ${trackName}`,
            description: trackName,
            status: 'running',
            progress: 0,
            service
        })
    }

    function startSyncTask(
        serviceName: string,
        initialPhase?: string,
        accountId?: number | null
    ): string {
        const { rootService, phase, formattedName } = parseServiceAndPhase(serviceName, initialPhase)
        const taskId = generateTaskId('sync', rootService)

        const existing = tasks.value.get(taskId)
        if (existing) {
            updateTask(taskId, {
                status: 'running',
                progress: 0,
                current: 0,
                total: 0,
                phase: initialPhase || existing.phase || 'Initializing',
                description: `Syncing ${formattedName}...`,
                error: undefined,
                requiresAuth: false,
                // The previous run's account must not survive into this one.
                accountId,
            })
            return taskId
        }

        return addTask({
            id: taskId,
            type: 'sync',
            name: `Syncing ${formattedName}`,
            description: `Importing library from ${formattedName}`,
            status: 'running',
            progress: 0,
            current: 0,
            total: 0,
            service: formattedName,
            phase: initialPhase || 'Initializing',
            accountId,
        })
    }

    function updateSyncProgress(
        serviceName: string,
        data: {
            phase?: string
            current?: number
            total?: number
            progress?: number
            message?: string
            imported?: number
            favorites?: number
            accountId?: number | null
        }
    ): void {
        const { rootService, phase: parsedPhase, formattedName } = parseServiceAndPhase(serviceName, data.phase)
        const taskId = generateTaskId('sync', rootService)

        const current = data.current
        const total = data.total
        const progress = total && total > 0 && current !== undefined
            ? Math.min(100, Math.round((current / total) * 100))
            : (data.progress !== undefined ? data.progress : 0)

        const phase = data.phase || parsedPhase

        let description = data.message || ''
        if (!description && phase) {
            description = `Phase: ${phase}`
            if (current !== undefined && total !== undefined && total > 0) {
                description += ` (${current}/${total})`
            }
        }
        if (data.imported !== undefined || data.favorites !== undefined) {
            const counts: string[] = []
            if (data.imported !== undefined) counts.push(`${data.imported} imported`)
            if (data.favorites !== undefined) counts.push(`${data.favorites} favorites`)
            if (counts.length > 0) {
                description = description ? `${description} • ${counts.join(', ')}` : counts.join(', ')
            }
        }

        if (!tasks.value.has(taskId)) {
            addTask({
                id: taskId,
                type: 'sync',
                name: `Syncing ${formattedName}`,
                description: description || `Importing library from ${formattedName}`,
                status: 'running',
                progress,
                current,
                total,
                service: formattedName,
                phase,
                importedCount: data.imported,
                favoriteCount: data.favorites,
                accountId: data.accountId,
            })
        } else {
            const existing = tasks.value.get(taskId)!
            const next = new Map(tasks.value)
            next.set(taskId, {
                ...existing,
                status: 'running',
                error: undefined,
                requiresAuth: false,
                ...(data.accountId != null && { accountId: data.accountId }),
                progress: Math.min(100, Math.max(0, progress || existing.progress)),
                ...(current !== undefined && { current }),
                ...(total !== undefined && { total }),
                ...(phase && { phase }),
                ...(data.imported !== undefined && { importedCount: data.imported }),
                ...(data.favorites !== undefined && { favoriteCount: data.favorites }),
                description: description || existing.description,
            })
            tasks.value = next
        }
    }

    function completeSyncTask(
        serviceName: string,
        success: boolean = true,
        options?: {
            imported?: number
            favorites?: number
            message?: string
            error?: string
            requiresAuth?: boolean
        }
    ): void {
        const { rootService } = parseServiceAndPhase(serviceName)
        const taskId = generateTaskId('sync', rootService)
        completeTask(taskId, success, options?.error, options)
    }

    function failSyncTask(serviceName: string, error: string, requiresAuth?: boolean): void {
        const { rootService } = parseServiceAndPhase(serviceName)
        const taskId = generateTaskId('sync', rootService)
        completeTask(taskId, false, error, { requiresAuth })
    }

    function startImportTask(source: string, total?: number): string {
        return addTask({
            id: generateTaskId('import', source),
            type: 'import',
            name: `Importing from ${source}`,
            status: 'running',
            progress: 0,
            current: 0,
            total
        })
    }

    function startScanTask(path: string): string {
        return addTask({
            id: generateTaskId('scan', Date.now()),
            type: 'scan',
            name: 'Scanning local files',
            description: path,
            status: 'running',
            progress: 0
        })
    }

    // Structured Event Handlers

    /**
     * Imported/favourite track counters of a sync event.
     *
     * `SyncProgressEvent` serializes its fields in snake_case
     * (`imported_tracks_total`, `favorite_tracks_total`, see
     * src-tauri/src/commands/types.rs:137-138) while `import-complete`
     * publishes them already renamed to `imported`/`favorites`. Reading a
     * single pair of names left the counters undefined forever.
     */
    function readSyncCounters(payload: any): { imported?: number; favorites?: number } {
        const imported = payload.imported ?? payload.imported_tracks_total
        const favorites = payload.favorites ?? payload.favorite_tracks_total
        return {
            imported: typeof imported === 'number' ? imported : undefined,
            favorites: typeof favorites === 'number' ? favorites : undefined
        }
    }

    function handleSyncProgressEvent(payload: any) {
        if (!payload || !payload.service) return
        const { status, error, requires_auth, current, total, progress, message, phase } = payload
        const { imported, favorites } = readSyncCounters(payload)

        if (status === 'failed' || status === 'error' || requires_auth || status === 'stale_source' || status === 'rejected_quality') {
            const failedId = generateTaskId('sync', parseServiceAndPhase(payload.service).rootService)
            if (payload.account_id != null) updateTask(failedId, { accountId: payload.account_id })
            failSyncTask(payload.service, error || message || 'Sync failed', !!requires_auth)
            return
        }

        if (status === 'completed' || status === 'complete') {
            completeSyncTask(payload.service, true, {
                imported,
                favorites,
                message: message || 'Sync completed'
            })
            return
        }

        updateSyncProgress(payload.service, {
            phase,
            current,
            total,
            progress,
            message,
            imported,
            favorites,
            accountId: payload.account_id,
        })
    }

    function handleSyncCompleteEvent(payload: any) {
        if (!payload || !payload.service) return
        const { imported, favorites } = readSyncCounters(payload)
        completeSyncTask(payload.service, payload.success !== false, {
            imported,
            favorites,
            message: payload.message || `Successfully synced ${formatServiceName(payload.service)}`
        })
    }

    function handleSyncFailedEvent(payload: any) {
        if (!payload || !payload.service) return
        failSyncTask(
            payload.service,
            payload.error || payload.message || 'Sync failed',
            !!payload.requires_auth
        )
    }

    // Initialize event listeners (idempotent)
    function initEventListeners(): void {
        if (initialized.value) return
        initialized.value = true

        // Clean any stale listeners first
        unlistenFns.forEach(fn => fn())
        unlistenFns = []

        // 1. Download progress events
        eventBus.on(TauriEvents.DOWNLOAD_PROGRESS, (payload: any) => {
            if (!payload) return
            const { queue_id, status, progress_percent, title, artist, message, error } = payload
            const taskId = generateTaskId('download', queue_id)
            const taskName = title ? `Downloading ${title}` : 'Downloading track'
            const taskDesc = artist ? `${artist} - ${title}` : (message || title)

            let createdNow = false
            if (status === 'started' || !tasks.value.has(taskId)) {
                if (!tasks.value.has(taskId)) {
                    addTask({
                        id: taskId,
                        type: 'download',
                        name: taskName,
                        description: taskDesc,
                        status: 'running',
                        progress: progress_percent || 0,
                        current: progress_percent || 0,
                        total: 100
                    })
                    createdNow = true
                }
            }

            // X-31: the same queue item running again (a retry) is not failed.
            const previous = tasks.value.get(taskId)?.status
            const terminal = ['complete', 'completed', 'failed', 'stale_source', 'error', 'rejected_quality', 'cancelled', 'canceled']
            let retriedNow = false
            if (previous === 'failed' && !terminal.includes(status)) {
                pendingDownloadProgress.delete(taskId)
                updateTask(taskId, {
                    status: 'running',
                    error: undefined,
                    progress: Math.min(100, Math.max(0, progress_percent || 0)),
                    ...(taskDesc !== undefined && { description: taskDesc }),
                })
                retriedNow = true
            }

            if (status === 'cancelled' || status === 'canceled') {
                removeTask(taskId)
            } else if (status === 'complete' || status === 'completed') {
                completeTask(taskId, true)
            } else if (status === 'failed' || status === 'stale_source' || status === 'error' || status === 'rejected_quality') {
                const errMsg = error || message || 'Download failed'
                completeTask(taskId, false, errMsg)
            } else if (!createdNow && !retriedNow) {
                enqueueDownloadProgress(taskId, progress_percent || 0, taskDesc)
            }
        }).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        // 2. Import & Sync progress events
        eventBus.on(TauriEvents.IMPORT_PROGRESS, handleSyncProgressEvent).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        eventBus.on(TauriEvents.SYNC_PROGRESS, handleSyncProgressEvent).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        // 3. Import & Sync complete events
        eventBus.on(TauriEvents.IMPORT_COMPLETE, handleSyncCompleteEvent).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        eventBus.on(TauriEvents.SYNC_COMPLETE, handleSyncCompleteEvent).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        // 4. Import & Sync failed events
        eventBus.on(TauriEvents.IMPORT_FAILED, handleSyncFailedEvent).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        eventBus.on(TauriEvents.SYNC_FAILED, handleSyncFailedEvent).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        // 5. Auth session expired event
        eventBus.on(TauriEvents.AUTH_SESSION_EXPIRED, (payload: any) => {
            if (payload?.service) {
                failSyncTask(payload.service, payload.error || 'Authentication required', true)
            }
        }).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })

        // 6. Background enrichment events
        eventBus.on(TauriEvents.ENRICHMENT_STATUS, (payload: any) => {
            if (!payload) return
            const { type, status, pending, enriched, processed, message } = payload
            const taskId = generateTaskId('metadata', type)

            const typeNames: Record<string, string> = {
                musicbrainz: 'MusicBrainz',
                spotify: 'Spotify Audio Features',
                lastfm: 'Last.fm Genre',
                idle: 'Background Enrichment'
            }
            const typeName = typeNames[type] || type

            if (status === 'running') {
                if (!tasks.value.has(taskId)) {
                    addTask({
                        id: taskId,
                        type: 'metadata',
                        name: `${typeName}`,
                        description: message,
                        status: 'running',
                        progress: 0,
                        total: pending || 100,
                        origin: 'auto'
                    })
                } else if (tasks.value.get(taskId)?.status === 'failed') {
                    updateTask(taskId, { status: 'running', description: message, error: undefined })
                } else {
                    updateTask(taskId, { description: message })
                }
            } else if (status === 'completed') {
                if (tasks.value.has(taskId)) {
                    const progress = enriched && processed ? Math.round((enriched / processed) * 100) : 100
                    updateTask(taskId, {
                        progress,
                        description: message,
                        current: enriched,
                        total: processed
                    })
                    // Per-track completion: the worker emits one of these per
                    // track, and completing here made syncState flip for every
                    // track (one get_service_statuses + re-render each). Only a
                    // batch-level event without track_id ends the run; the
                    // worker sends one when the queue drains.
                    if (!payload.track_id) {
                        completeTask(taskId, true)
                    }
                }
            } else if (status === 'error') {
                if (tasks.value.has(taskId)) {
                    if (!payload.track_id) {
                        completeTask(taskId, false, message)
                    } else {
                        // One track failed: keep the run alive, surface the reason
                        updateTask(taskId, { description: message })
                    }
                } else {
                    addTask({
                        id: taskId,
                        type: 'metadata',
                        name: typeName,
                        description: message,
                        status: 'failed',
                        progress: 0,
                        error: message,
                        origin: 'auto'
                    })
                }
            } else if (status === 'waiting') {
                removeTask(taskId)
            }
        }).then(unlisten => {
            if (unlisten) unlistenFns.push(unlisten)
        })
    }

    return {
        // State (readonly)
        tasks: readonly(tasks),
        allTasks,
        activeTasks,
        hasActiveTasks,
        activeTaskCount,
        overallProgress,
        aggregateProgress,
        hasDeterminateProgress,
        isAnyDownloading,
        downloadingCount,

        // Actions
        addTask,
        updateTask,
        updateTaskProgress,
        completeTask,
        removeTask,
        cancelTask,
        pauseTask,
        resumeTask,
        clearCompleted,
        clearFailed,
        retryTask,

        // Helpers
        startDownloadTask,
        startSyncTask,
        updateSyncProgress,
        completeSyncTask,
        failSyncTask,
        startImportTask,
        startScanTask,
        generateTaskId,

        // Init & Reset
        initEventListeners,
        resetGlobalTasks,
    }
}

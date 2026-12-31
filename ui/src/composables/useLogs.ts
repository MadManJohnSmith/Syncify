/**
 * System Logs Composable (S170)
 * 
 * Shared global reactive state for structured system and audit logs.
 * Integrates with Rust native ring buffer, captures background events,
 * and maintains history across tab changes without mock logs.
 */

import { formatActionError } from './useActionError'
import { ref, readonly, toRaw, triggerRef } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getSystemLogs, clearSystemLogs as apiClearSystemLogs, exportSystemLogs as apiExportSystemLogs, type SystemLogEntry } from '@/api/logs'
import { toolsApi, type DialogPathSelection } from '@/api/tools'
import { TauriEvents, invokeCommand } from '@/api/tauri'
import { useToast } from './useToast'
import { copyText } from '@/utils/clipboard'
import {
    STREAMING_SERVICE_IDS,
    formatServiceName,
    getServiceLogBadgeClass,
} from '@/utils/serviceMetadata'

export interface LogEntry {
    id: string
    time: string
    level: 'info' | 'warn' | 'error' | 'success' | 'debug' | 'trace'
    provider: string
    category: string
    message: string
    rawCategory: 'enrichment' | 'downloads' | 'system' | 'library' | 'database' | 'security' | 'worker'
    details?: any
}

// Global singleton in-memory state
const logs = ref<LogEntry[]>([])
const initialized = ref(false)
const isListening = ref(false)
const loadError = ref<string | null>(null)
let unlistenFns: UnlistenFn[] = []
let logIdCounter = 1000

// O(1) index of committed log entries in toRaw(logs.value)
const logIndexById = new Map<string, number>()

// Pending batch queue flushed at most once per animation frame (with timer fallback)
let pendingQueue: LogEntry[] = []
const pendingIndexById = new Map<string, number>()
let flushFrameId: number | null = null
let flushTimerId: ReturnType<typeof setTimeout> | null = null
let unloadListenerBound = false

export const SESSION_STORAGE_KEY = 'syncify_cached_logs'

/** Trailing debounce delay (ms) before scheduling idle sessionStorage persistence. */
export const PERSIST_DEBOUNCE_MS = 750

/** Fallback delay (ms) if requestAnimationFrame is throttled (e.g. background tab). */
const FLUSH_FALLBACK_MS = 50

/** Delay (ms) when requestAnimationFrame is unavailable (non-browser environments). */
const FLUSH_NO_RAF_MS = 16

/**
 * R15 / limits: the native ring buffer keeps 2000 entries
 * (`services::logging::DEFAULT_BUFFER_CAPACITY`); the UI fell short at 1000.
 * Anything older than that is recovered from disk with `read_log_history`.
 */
export const MAX_LOG_ENTRIES = 2000

/** Page size used when paging through the on-disk log history. */
export const HISTORY_PAGE_SIZE = 500

/**
 * Format ISO timestamp or Date into HH:MM:SS
 */
export function formatLogTime(isoOrDate?: string | Date): string {
    if (!isoOrDate) {
        return new Date().toTimeString().split(' ')[0]
    }
    if (isoOrDate instanceof Date) {
        return isoOrDate.toTimeString().split(' ')[0]
    }
    try {
        const d = new Date(isoOrDate)
        if (isNaN(d.getTime())) {
            // Already HH:MM:SS format
            if (typeof isoOrDate === 'string' && isoOrDate.includes(':') && isoOrDate.length <= 8) {
                return isoOrDate
            }
            return new Date().toTimeString().split(' ')[0]
        }
        return d.toTimeString().split(' ')[0]
    } catch {
        return new Date().toTimeString().split(' ')[0]
    }
}

const LOG_STREAMING_MATCHERS: ReadonlyArray<readonly [string, string]> = STREAMING_SERVICE_IDS.map((id) => [
    id === 'apple_music' ? 'apple' : id,
    id,
])

function matchLogStreamingService(lower: string): string | null {
    for (const [needle, serviceId] of LOG_STREAMING_MATCHERS) {
        if (lower.includes(needle)) return serviceId
    }
    return null
}

/**
 * Normalize provider / module name for badges and UI categorization
 */
export function normalizeProviderName(raw?: string): string {
    if (!raw) return 'System'
    const lower = raw.toLowerCase()
    const matchedService = matchLogStreamingService(lower)
    if (matchedService) return formatServiceName(matchedService)
    if (lower.includes('musicbrainz')) return formatServiceName('musicbrainz')
    if (lower.includes('lastfm')) return formatServiceName('lastfm')
    if (lower.includes('enrichment')) return 'Enrichment'
    if (lower.includes('downloader') || lower.includes('download')) return 'Downloads'
    if (lower.includes('worker')) return 'Worker'
    if (lower.includes('database') || lower.includes('db') || lower.includes('sqlx')) return 'Database'
    if (lower.includes('filesystem') || lower.includes('scanner') || lower.includes('organize')) return 'Filesystem'
    if (lower.includes('security') || lower.includes('crypto') || lower.includes('auth')) return 'Security'
    if (lower.includes('library')) return 'Library'
    if (lower.includes('lyrics')) return 'Lyrics'
    return raw.charAt(0).toUpperCase() + raw.slice(1)
}

/**
 * Get CSS badge styling for severity levels
 */
export function getLevelBadgeClass(level: string): string {
    switch (level.toLowerCase()) {
        case 'error': return 'bg-error/10 text-error border border-error/30'
        case 'warn':
        case 'warning': return 'bg-warn/10 text-warn border border-warn/30'
        case 'success': return 'bg-ok/10 text-ok border border-ok/30'
        case 'info': return 'bg-info/10 text-info border border-info/30'
        case 'debug': return 'bg-accent-soft text-accent-ink border border-accent/30'
        case 'trace': return 'bg-elevated text-ink-2 border border-line'
        default: return 'bg-elevated text-ink-2 border border-line'
    }
}

/**
 * Get CSS badge styling for providers
 */
export function getProviderBadgeClass(provider: string): string {
    const p = (provider || '').toLowerCase()
    const matchedService = matchLogStreamingService(p)
    if (matchedService) {
        const badgeClass = getServiceLogBadgeClass(matchedService)
        if (badgeClass) return badgeClass
    }
    if (p.includes('musicbrainz') || p.includes('enrichment')) return 'bg-warn/10 text-warn border border-warn/20'
    if (p.includes('lastfm') || p.includes('security')) return 'bg-error/10 text-error border border-error/20'
    if (p.includes('download') || p.includes('worker') || p.includes('lyrics')) return 'bg-accent-soft text-accent-ink border border-accent/20'
    if (p.includes('database') || p.includes('filesystem')) return 'bg-info/10 text-info border border-info/20'
    return 'bg-elevated text-ink-2 border border-line'
}

/**
 * Sensitive key patterns to redact in objects/details
 */
const SENSITIVE_KEY_REGEX = /(password|passwd|pwd|secret|api[_-]?key|apikey|cookie|credential|credentials|token|authorization|^auth$|[_-]auth$|[_-]auth[_-]|(?:^|[_-])(?:arl|sp[_-]?dc|sp[_-]?key)(?:$|[_-]))/i

/**
 * Regular expressions for detecting secrets in strings
 */
const BEARER_REGEX = /\b(bearer\s+)([a-zA-Z0-9_\-.=]+)/gi
const BASIC_AUTH_REGEX = /\b(basic\s+)([a-zA-Z0-9+/=]{8,})/gi
const COOKIE_HEADER_REGEX = /\b((?:set-)?cookie\s*:\s*)([^\r\n]+)/gi
const KEY_VALUE_SECRET_REGEX = /\b((?:token|access_token|refresh_token|api[_-]?key|apikey|secret|client[_-]?secret|password|passwd|pwd|auth_token|cookie|arl|sp_dc|sp_key)\s*[:=]\s*)(['"]?)([^'"\s,;&)]+)(\2)/gi
const SIGNED_URL_PARAM_REGEX = /\b((?:Signature|Expires|Key-Pair-Id)=)([A-Za-z0-9_\-.%+=]+)/gi
const OAUTH_CODE_QUERY_REGEX = /([?&]code=)([A-Za-z0-9_\-.%+=]+)/gi
const BASIC_AUTH_URL_REGEX = /(https?:\/\/)([^:\s]+):([^@\s]+)@/gi
const JWT_REGEX = /\beyJ[a-zA-Z0-9_-]{10,}\.eyJ[a-zA-Z0-9_-]{10,}\.[a-zA-Z0-9_-]+/g

/**
 * Redact sensitive strings (tokens, bearer, passwords, api keys, cookies, URLs with credentials, signed URLs, JWTs)
 */
export function redactSecretString(str: string): string {
    if (!str || typeof str !== 'string') return str
    return str
        .replace(BEARER_REGEX, '$1[REDACTED]')
        .replace(BASIC_AUTH_REGEX, '$1[REDACTED]')
        .replace(COOKIE_HEADER_REGEX, '$1[REDACTED]')
        .replace(KEY_VALUE_SECRET_REGEX, '$1$2[REDACTED]$4')
        .replace(SIGNED_URL_PARAM_REGEX, '$1[REDACTED]')
        .replace(OAUTH_CODE_QUERY_REGEX, '$1[REDACTED]')
        .replace(BASIC_AUTH_URL_REGEX, '$1$2:[REDACTED]@')
        .replace(JWT_REGEX, '[REDACTED_JWT]')
}

/**
 * Recursively redact secrets in objects, arrays, or primitive values
 */
export function redactSensitiveData<T = any>(val: T, visited = new WeakSet()): T {
    if (val === null || val === undefined) return val
    if (typeof val === 'string') {
        return redactSecretString(val) as unknown as T
    }
    if (typeof val !== 'object') {
        return val
    }
    if (visited.has(val as object)) {
        return '[CIRCULAR]' as unknown as T
    }
    visited.add(val as object)

    if (Array.isArray(val)) {
        return val.map(item => redactSensitiveData(item, visited)) as unknown as T
    }

    const result: Record<string, any> = {}
    for (const [key, value] of Object.entries(val)) {
        if (SENSITIVE_KEY_REGEX.test(key)) {
            result[key] = '[REDACTED]'
        } else {
            result[key] = redactSensitiveData(value, visited)
        }
    }
    return result as T
}

/**
 * Redact a single LogEntry before serialization/persistence
 */
export function redactLogEntry(entry: LogEntry): LogEntry {
    return {
        ...entry,
        message: redactSecretString(entry.message),
        details: entry.details !== undefined ? redactSensitiveData(entry.details) : undefined,
    }
}

let persistDebounceTimer: ReturnType<typeof setTimeout> | null = null
let persistIdleHandle: number | null = null
let persistIdleFallbackTimer: ReturnType<typeof setTimeout> | null = null
let latestEntriesToPersist: LogEntry[] | null = null

function cancelPendingPersist() {
    if (persistDebounceTimer !== null) {
        clearTimeout(persistDebounceTimer)
        persistDebounceTimer = null
    }
    if (persistIdleHandle !== null) {
        if (typeof window !== 'undefined' && typeof window.cancelIdleCallback === 'function') {
            window.cancelIdleCallback(persistIdleHandle)
        }
        persistIdleHandle = null
    }
    if (persistIdleFallbackTimer !== null) {
        clearTimeout(persistIdleFallbackTimer)
        persistIdleFallbackTimer = null
    }
}

function writeEntriesToSessionStorage(entries: LogEntry[]) {
    try {
        if (typeof window !== 'undefined' && window.sessionStorage) {
            const slice = entries.slice(0, 200).map(redactLogEntry)
            window.sessionStorage.setItem(SESSION_STORAGE_KEY, JSON.stringify(slice))
        }
    } catch {
        // Ignore session storage quota or restriction errors
    }
}

/**
 * Safely cache recent logs to sessionStorage using a trailing debounce scheduled
 * on idle (`requestIdleCallback` with `setTimeout` fallback) to avoid main-thread
 * stalls during log bursts. Sanitizes and redacts all secrets before every write.
 */
export function persistToSessionStorage(entries: LogEntry[], immediate: boolean = false) {
    if (immediate) {
        cancelPendingPersist()
        latestEntriesToPersist = null
        writeEntriesToSessionStorage(entries)
        return
    }

    latestEntriesToPersist = entries
    cancelPendingPersist()

    persistDebounceTimer = setTimeout(() => {
        persistDebounceTimer = null
        const runWrite = () => {
            persistIdleHandle = null
            persistIdleFallbackTimer = null
            const toWrite = latestEntriesToPersist
            latestEntriesToPersist = null
            if (toWrite) {
                writeEntriesToSessionStorage(toWrite)
            }
        }

        if (typeof window !== 'undefined' && typeof window.requestIdleCallback === 'function') {
            persistIdleHandle = window.requestIdleCallback(runWrite, { timeout: 1000 })
        } else {
            persistIdleFallbackTimer = setTimeout(runWrite, 0)
        }
    }, PERSIST_DEBOUNCE_MS)
}

function rebuildLogIndex(entries: LogEntry[]) {
    logIndexById.clear()
    for (let i = 0; i < entries.length; i++) {
        logIndexById.set(entries[i].id, i)
    }
}

function cancelScheduledFlush() {
    if (flushFrameId !== null) {
        if (typeof cancelAnimationFrame === 'function') {
            cancelAnimationFrame(flushFrameId)
        }
        flushFrameId = null
    }
    if (flushTimerId !== null) {
        clearTimeout(flushTimerId)
        flushTimerId = null
    }
}

/**
 * Flush all queued log entries into the reactive buffer in a single batch.
 * Triggers `triggerRef(logs)` at most once and schedules trailing idle persistence.
 */
export function flushPendingLogs() {
    cancelScheduledFlush()
    if (pendingQueue.length === 0) return

    const batch = pendingQueue
    pendingQueue = []
    pendingIndexById.clear()

    const rawLogs = toRaw(logs.value)
    const newEntries: LogEntry[] = []

    // Walk newest-to-oldest so newEntries is newest-first and capped at MAX_LOG_ENTRIES
    for (let i = batch.length - 1; i >= 0; i--) {
        const item = batch[i]
        const existingIdx = logIndexById.get(item.id)
        if (existingIdx !== undefined) {
            rawLogs[existingIdx] = item
        } else if (newEntries.length < MAX_LOG_ENTRIES) {
            newEntries.push(item)
        }
    }

    if (newEntries.length > 0) {
        const newLen = newEntries.length
        const keepOld = Math.max(0, MAX_LOG_ENTRIES - newLen)
        const actualKeepOld = Math.min(rawLogs.length, keepOld)
        rawLogs.length = newLen + actualKeepOld

        // Shift kept old entries right in a single pass (backwards to avoid clobbering)
        for (let i = actualKeepOld - 1; i >= 0; i--) {
            rawLogs[i + newLen] = rawLogs[i]
        }
        for (let i = 0; i < newLen; i++) {
            rawLogs[i] = newEntries[i]
        }
        rebuildLogIndex(rawLogs)
    }

    triggerRef(logs)
    persistToSessionStorage(rawLogs)
}

function scheduleFlush() {
    if (flushFrameId !== null || flushTimerId !== null) return

    if (typeof requestAnimationFrame === 'function') {
        flushFrameId = requestAnimationFrame(() => {
            flushFrameId = null
            flushPendingLogs()
        })
        // Safety fallback when rAF is paused (e.g. backgrounded window)
        flushTimerId = setTimeout(() => {
            flushTimerId = null
            flushPendingLogs()
        }, FLUSH_FALLBACK_MS)
    } else {
        flushTimerId = setTimeout(() => {
            flushTimerId = null
            flushPendingLogs()
        }, FLUSH_NO_RAF_MS)
    }
}

function handlePageUnload() {
    flushPendingLogs()
    const rawLogs = toRaw(logs.value)
    if (latestEntriesToPersist !== null || rawLogs.length > 0) {
        persistToSessionStorage(rawLogs, true)
    }
}

function bindUnloadPersistence() {
    if (unloadListenerBound || typeof window === 'undefined') return
    window.addEventListener('beforeunload', handlePageUnload)
    window.addEventListener('pagehide', handlePageUnload)
    unloadListenerBound = true
}

function unbindUnloadPersistence() {
    if (!unloadListenerBound || typeof window === 'undefined') return
    window.removeEventListener('beforeunload', handlePageUnload)
    window.removeEventListener('pagehide', handlePageUnload)
    unloadListenerBound = false
}

/**
 * Convert backend SystemLogEntry into frontend LogEntry
 */
export function mapSystemLogToLogEntry(sys: SystemLogEntry): LogEntry {
    const rawCategory = sys.module.toLowerCase().includes('enrichment') ? 'enrichment'
        : sys.module.toLowerCase().includes('download') ? 'downloads'
        : sys.module.toLowerCase().includes('database') || sys.module.toLowerCase().includes('db') ? 'database'
        : sys.module.toLowerCase().includes('worker') ? 'worker'
        : sys.module.toLowerCase().includes('library') ? 'library'
        : 'system'

    return {
        id: sys.id || `sys-${++logIdCounter}`,
        time: formatLogTime(sys.timestamp),
        level: sys.level as any,
        provider: normalizeProviderName(sys.module),
        category: sys.module || normalizeProviderName(sys.target),
        message: sys.message,
        rawCategory,
        details: sys.fields,
    }
}

/**
 * R15: history read from disk carries past dates, so the time column includes
 * the date when the entry is not from today ("MM-DD HH:MM:SS").
 */
export function formatHistoryLogTime(isoOrDate?: string | Date): string {
    try {
        const d = isoOrDate instanceof Date ? isoOrDate : new Date(isoOrDate ?? '')
        if (isNaN(d.getTime())) return formatLogTime(isoOrDate)
        if (d.toDateString() === new Date().toDateString()) {
            return d.toTimeString().split(' ')[0]
        }
        const mm = String(d.getMonth() + 1).padStart(2, '0')
        const dd = String(d.getDate()).padStart(2, '0')
        return `${mm}-${dd} ${d.toTimeString().split(' ')[0]}`
    } catch {
        return formatLogTime(isoOrDate)
    }
}

/**
 * Convert a history SystemLogEntry (read from the rotating files on disk)
 * into a frontend LogEntry, keeping the date in the time column.
 */
export function mapHistorySystemLogToLogEntry(sys: SystemLogEntry): LogEntry {
    return {
        ...mapSystemLogToLogEntry(sys),
        time: formatHistoryLogTime(sys.timestamp),
    }
}

/** Filters accepted by loadLogHistory / exportLogHistory. */
export interface LogHistoryFilters {
    from?: string
    to?: string
    level?: string
    module?: string
    query?: string
}

/** One page of the on-disk log history returned by `read_log_history`. */
export interface LogHistoryPage {
    entries: LogEntry[]
    total: number
    offset: number
    limit: number
    hasMore: boolean
}

/**
 * Reset all logs and listeners (primarily for tests)
 */
export function resetLogs(initialEntries: LogEntry[] = []) {
    cancelScheduledFlush()
    cancelPendingPersist()
    latestEntriesToPersist = null
    pendingQueue = []
    pendingIndexById.clear()
    unbindUnloadPersistence()

    logs.value = [...initialEntries]
    rebuildLogIndex(toRaw(logs.value))
    unlistenFns.forEach(fn => fn())
    unlistenFns = []
    initialized.value = false
    isListening.value = false
    loadError.value = null
    try {
        if (typeof window !== 'undefined' && window.sessionStorage) {
            window.sessionStorage.removeItem(SESSION_STORAGE_KEY)
        }
    } catch {
        // Ignore
    }
}

export function useLogs() {
    const toast = useToast()

    /**
     * Queue a structured log entry for frame-batched insertion into the reactive buffer.
     * Deduplicates within the pending batch in O(1) and flushes once per animation frame.
     */
    function addLog(entry: Omit<LogEntry, 'id' | 'time'> & { id?: string; time?: string }) {
        const timeStr = entry.time || formatLogTime()
        const idStr = entry.id || String(++logIdCounter)

        const fullEntry: LogEntry = {
            id: idStr,
            time: timeStr,
            level: entry.level,
            provider: normalizeProviderName(entry.provider),
            category: entry.category || normalizeProviderName(entry.provider),
            message: entry.message,
            rawCategory: entry.rawCategory,
            details: entry.details,
        }

        const pendingIdx = pendingIndexById.get(idStr)
        if (pendingIdx !== undefined) {
            pendingQueue[pendingIdx] = fullEntry
        } else {
            pendingIndexById.set(idStr, pendingQueue.length)
            pendingQueue.push(fullEntry)
        }

        scheduleFlush()
    }

    /**
     * Fetch logs directly from backend IPC
     */
    async function fetchLogs(params?: { limit?: number; level_filter?: string; module_filter?: string; search?: string }) {
        try {
            const fetchedLogs = await getSystemLogs(params)
            loadError.value = null
            if (fetchedLogs && Array.isArray(fetchedLogs) && fetchedLogs.length > 0) {
                flushPendingLogs()
                const mapped = fetchedLogs.map(mapSystemLogToLogEntry)
                const rawLogs = toRaw(logs.value)
                let mutated = false
                for (const item of mapped) {
                    if (!logIndexById.has(item.id) && rawLogs.length < MAX_LOG_ENTRIES) {
                        logIndexById.set(item.id, rawLogs.length)
                        rawLogs.push(item)
                        mutated = true
                    }
                }
                if (mutated) {
                    triggerRef(logs)
                }
                persistToSessionStorage(rawLogs)
            }
        } catch (err) {
            console.warn('[useLogs] Could not fetch native backend logs:', err)
            loadError.value = formatActionError(err, 'Could not load system logs from the desktop backend.')
        }
    }

    /**
     * Clear displayed logs and backend ring buffer
     */
    async function clearLogs() {
        let backendError: unknown = null
        try {
            await apiClearSystemLogs()
        } catch (err) {
            backendError = err
            console.warn('[useLogs] Could not clear native backend logs:', err)
        }
        cancelScheduledFlush()
        cancelPendingPersist()
        latestEntriesToPersist = null
        pendingQueue = []
        pendingIndexById.clear()
        logIndexById.clear()
        logs.value = []
        try {
            if (typeof window !== 'undefined' && window.sessionStorage) {
                window.sessionStorage.removeItem(SESSION_STORAGE_KEY)
            }
        } catch {
            // Ignore storage errors when clearing session logs
        }
        if (backendError !== null) {
            toast.error(
                'Could not clear backend logs',
                `Cleared local view, but the backend log buffer could not be cleared: ${formatActionError(backendError)}`,
            )
            return
        }
        toast.success('Logs Cleared', 'System and console logs buffer cleared')
    }

    /**
     * Copy displayed/filtered logs to clipboard
     */
    async function copyLogs(filteredList?: LogEntry[]): Promise<boolean> {
        const listToCopy = filteredList || logs.value
        if (listToCopy.length === 0) return false
        const text = listToCopy.map(l => `[${l.time}] [${l.level.toUpperCase()}] [${l.provider}] [${l.category}] ${l.message}`).join('\n')
        try {
            await copyText(text)
            toast.success('Copied', `${listToCopy.length} log lines copied to clipboard`)
            return true
        } catch {
            toast.error('Copy Failed', 'Could not copy logs to clipboard')
            return false
        }
    }

    /**
     * Export all system logs to a text file download
     */
    async function exportLogsFile(filteredList?: LogEntry[]): Promise<void> {
        try {
            let content = ''
            try {
                content = await apiExportSystemLogs()
            } catch {
                // Fallback to in-memory formatting
                const list = filteredList || logs.value
                content = `# Syncify Log Export - ${new Date().toISOString()}\n` +
                          list.map(l => `[${l.time}] [${l.level.toUpperCase()}] [${l.provider}] [${l.category}] ${l.message}`).join('\n')
            }

            const blob = new Blob([content], { type: 'text/plain;charset=utf-8' })
            const url = URL.createObjectURL(blob)
            const a = document.createElement('a')
            a.href = url
            a.download = `syncify-logs-${new Date().toISOString().replace(/[:.]/g, '-')}.txt`
            document.body.appendChild(a)
            a.click()
            document.body.removeChild(a)
            URL.revokeObjectURL(url)

            toast.success('Export Successful', 'Logs exported to text file')
        } catch (e) {
            console.error('Failed to export logs file:', e)
            toast.error('Export Failed', 'Could not export logs file')
        }
    }

    /**
     * Export a specific in-memory list of log entries (e.g. memory-only Success rows)
     * directly to a downloadable plain-text file without querying the disk log buffer.
     */
    function exportMemoryLogs(
        entries: readonly LogEntry[],
        options?: { level?: string; module?: string },
    ): boolean {
        if (entries.length === 0) {
            toast.info('Nothing to Export', 'No in-memory log entries match the current filters')
            return false
        }
        try {
            const headerLines = [
                `# Syncify In-Memory Log Export - Generated ${new Date().toISOString()}`,
            ]
            if (options?.level) {
                headerLines.push(`# Level: ${options.level}`)
            }
            if (options?.module) {
                headerLines.push(`# Module: ${options.module}`)
            }
            headerLines.push('# --------------------------------------------------')
            const body = entries
                .map(l => `[${l.time}] [${l.level.toUpperCase()}] [${l.provider}] [${l.category}] ${l.message}`)
                .join('\n')
            const content = `${headerLines.join('\n')}\n${body}\n`

            const blob = new Blob([content], { type: 'text/plain;charset=utf-8' })
            const url = URL.createObjectURL(blob)
            const a = document.createElement('a')
            a.href = url
            a.download = `syncify-memory-logs-${new Date().toISOString().replace(/[:.]/g, '-')}.txt`
            document.body.appendChild(a)
            a.click()
            document.body.removeChild(a)
            URL.revokeObjectURL(url)

            toast.success('Export Successful', `${entries.length} in-memory log entries exported`)
            return true
        } catch (e) {
            console.error('Failed to export in-memory logs:', e)
            toast.error('Export Failed', 'Could not export in-memory logs')
            return false
        }
    }

    /**
     * R15: load a page of the on-disk log history (rotating files read back by
     * the `read_log_history` command) merged into the live log list.
     * History entries carry stable ids (`hist-...`) so re-loading or paging
     * never duplicates them.
     */
    async function loadLogHistory(
        filters: LogHistoryFilters & { offset?: number; limit?: number },
    ): Promise<LogHistoryPage> {
        const offset = filters.offset ?? 0
        const limit = filters.limit ?? HISTORY_PAGE_SIZE
        const raw = await invokeCommand<unknown>('read_log_history', {
            from: filters.from ?? null,
            to: filters.to ?? null,
            level: filters.level ?? null,
            module: filters.module ?? null,
            query: filters.query ?? null,
            offset,
            limit,
        })

        const rec = (raw ?? {}) as Record<string, any>
        const rawEntries = Array.isArray(rec.entries) ? rec.entries : []
        const mapped: LogEntry[] = rawEntries.map((entry: any) => mapHistorySystemLogToLogEntry(entry as SystemLogEntry))

        // Newest-first pages: page 2+ (older entries) appends below what is
        // already on screen; ids are stable so reloads do not duplicate rows.
        flushPendingLogs()
        const rawLogs = toRaw(logs.value)
        let mutated = false
        for (const item of mapped) {
            if (!logIndexById.has(item.id) && rawLogs.length < MAX_LOG_ENTRIES) {
                logIndexById.set(item.id, rawLogs.length)
                rawLogs.push(item)
                mutated = true
            }
        }
        if (mutated) {
            triggerRef(logs)
        }
        persistToSessionStorage(rawLogs, true)

        const total = typeof rec.total === 'number' ? rec.total : mapped.length
        const pageLimit = typeof rec.limit === 'number' ? rec.limit : limit
        return {
            entries: mapped,
            total,
            offset: typeof rec.offset === 'number' ? rec.offset : offset,
            limit: pageLimit,
            hasMore: offset + mapped.length < total,
        }
    }

    /**
     * R15: export the filtered on-disk history. The backend-mediated native
     * dialog issues a single-use write grant for the destination path; all
     * feedback goes through useToast.
     */
    async function exportLogHistory(filters: LogHistoryFilters): Promise<boolean> {
        let selection: DialogPathSelection | null = null
        try {
            selection = await toolsApi.pickSaveFilePath({
                title: 'Export log history',
                defaultPath: `syncify-logs-history-${new Date().toISOString().slice(0, 10)}.txt`,
                filters: [{ name: 'Text', extensions: ['txt'] }],
            })
        } catch (e) {
            console.error('[useLogs] Native save dialog failed:', e)
            toast.error('Export Failed', 'Could not open the file dialog')
            return false
        }
        if (!selection) return false // User cancelled the dialog

        try {
            const raw = await invokeCommand<unknown>('export_log_range', {
                from: filters.from ?? null,
                to: filters.to ?? null,
                destPath: selection.path,
                level: filters.level ?? null,
                module: filters.module ?? null,
                query: filters.query ?? null,
                grantToken: selection.grantToken,
            })
            const rec = (raw ?? {}) as Record<string, any>
            const exportedCount = typeof rec.exportedCount === 'number' ? rec.exportedCount : 0
            toast.success('Export Successful', `Log history exported to ${rec.path || selection.path} (${exportedCount} entries)`)
            return true
        } catch (e) {
            console.error('[useLogs] Failed to export log history:', e)
            toast.error('Export Failed', `Could not export the log history: ${formatActionError(e)}`)
            return false
        }
    }

    /**
     * Initialize background event listeners across whole app lifecycle (idempotent)
     */
    async function initLogListeners() {
        if (initialized.value) return
        initialized.value = true

        // Clean any previous listeners
        unlistenFns.forEach(fn => fn())
        unlistenFns = []

        // Persist buffered logs immediately on page unload
        bindUnloadPersistence()

        // 1. Fetch existing log buffer from Rust backend
        await fetchLogs({ limit: 200 })

        // 2. Listen for live native Rust logs
        try {
            const unlistenLive = await listen<SystemLogEntry>(TauriEvents.LOG_EVENT, (event) => {
                if (!event.payload) return
                const mapped = mapSystemLogToLogEntry(event.payload)
                addLog(mapped)
            })
            unlistenFns.push(unlistenLive)
        } catch (e) {
            console.warn('[useLogs] Native syncify:log_event listener not available:', e)
        }

        // 3. Listen for enrichment events
        try {
            const unlistenEnrichment = await listen<any>(TauriEvents.ENRICHMENT_EVENT, (event) => {
                const payload = event.payload
                if (!payload) return
                const level: LogEntry['level'] = 
                    payload.status === 'completed' ? 'success' :
                    payload.status === 'failed' ? 'error' :
                    payload.status === 'rate_limited' ? 'warn' : 'info'

                addLog({
                    level,
                    provider: normalizeProviderName(payload.service || 'Enrichment'),
                    category: 'Enrichment',
                    message: payload.message || `Track ${payload.track_id}: status ${payload.status}`,
                    rawCategory: 'enrichment',
                    details: payload,
                })
            })
            unlistenFns.push(unlistenEnrichment)
        } catch (e) {
            console.warn('[useLogs] syncify:enrichment_event listener not available:', e)
        }

        // 4. Listen for download progress & completion events
        try {
            // El canal trae hasta 4 ticks de bytes por segundo y pista: cada
            // entrada es una búsqueda O(n) y un repintado del registro. Se
            // anota el cambio de fase o de estado y el desenlace, no el tick.
            const lastStepByDownload = new Map<string, string>()
            const unlistenDownloads = await listen<any>(TauriEvents.DOWNLOAD_PROGRESS, (event) => {
                const payload = event.payload
                if (!payload) return
                const status = (payload.status || '').toLowerCase()
                const downloadKey = String(payload.queue_id ?? payload.item_id ?? payload.track_id ?? '')
                if (downloadKey) {
                    const step = `${status}|${payload.phase ?? ''}`
                    const isFinal = payload.terminal === true || ['complete', 'completed', 'failed', 'cancelled', 'stale_source', 'rejected_quality'].includes(status)
                    if (isFinal) {
                        lastStepByDownload.delete(downloadKey)
                    } else if (lastStepByDownload.get(downloadKey) === step) {
                        return
                    } else {
                        lastStepByDownload.set(downloadKey, step)
                    }
                }
                const title = payload.title || payload.target_title || `Track #${payload.track_id || payload.queue_id}`
                const level: LogEntry['level'] = 
                    status === 'complete' || status === 'completed' ? 'success' :
                    status === 'failed' || status === 'stale_source' || status === 'rejected_quality' ? 'error' :
                    status === 'paused' ? 'warn' : 'info'

                const msg = payload.message 
                    ? `"${title}" - ${payload.message}` 
                    : (status === 'complete' || status === 'completed' 
                        ? `Downloaded "${title}" (100%) - Tags and sidecars verified.`
                        : (status === 'failed' 
                            ? `Download failed for "${title}": ${payload.error || payload.error_message || 'Unknown error'}`
                            : `Download in progress for "${title}": ${Math.round(payload.progress_percent || 0)}%`))

                addLog({
                    level,
                    provider: normalizeProviderName(payload.service_name || payload.service || 'Downloads'),
                    category: 'Downloads',
                    message: msg,
                    rawCategory: 'downloads',
                    details: payload,
                })
            })
            unlistenFns.push(unlistenDownloads)
        } catch (e) {
            console.warn('[useLogs] syncify:download_progress listener not available:', e)
        }

        // 5. Listen for general pipeline progress events
        try {
            const unlistenProgress = await listen<any>(TauriEvents.PROGRESS, (event) => {
                const payload = event.payload
                if (!payload) return
                // R15 (dedup): progress telemetry is NOT a log entry. Every
                // worker tick arrives identified by queue_id/item_id +
                // progress_percent and polluted the audit history. The progress
                // bar is fed by its own channel (syncify:download_progress →
                // store), download results still come in through that listener,
                // and pipeline events without a percentage (scan, organize…)
                // keep being logged here.
                const isDownloadProgressTick =
                    (payload.queue_id !== undefined && payload.queue_id !== null) ||
                    (payload.item_id !== undefined && payload.item_id !== null)
                if (isDownloadProgressTick && payload.progress_percent !== undefined && payload.progress_percent !== null) {
                    return
                }
                addLog({
                    level: payload.status === 'completed' ? 'success' : (payload.status === 'failed' ? 'error' : 'info'),
                    provider: normalizeProviderName(payload.provider || payload.operation || 'System'),
                    category: payload.operation || 'Pipeline',
                    message: payload.message || `Operation ${payload.operation || 'task'}: ${payload.status || 'in progress'}`,
                    rawCategory: 'system',
                    details: payload,
                })
            })
            unlistenFns.push(unlistenProgress)
        } catch (e) {
            console.warn('[useLogs] syncify:progress listener not available:', e)
        }

        // 6. Listen for system notifications
        try {
            const unlistenNotification = await listen<any>(TauriEvents.NOTIFICATION, (event) => {
                const payload = event.payload
                if (!payload) return
                addLog({
                    level: payload.level || payload.kind || 'info',
                    provider: 'System',
                    category: 'Notification',
                    message: payload.message || payload.title || 'System Notification',
                    rawCategory: 'system',
                    details: payload,
                })
            })
            unlistenFns.push(unlistenNotification)
        } catch (e) {
            console.warn('[useLogs] syncify:notification listener not available:', e)
        }

        isListening.value = true
    }

    return {
        // State
        logs: readonly(logs),
        rawLogs: logs,
        initialized: readonly(initialized),
        isListening: readonly(isListening),
        loadError: readonly(loadError),

        // Actions
        addLog,
        flushPendingLogs,
        clearLogs,
        copyLogs,
        exportLogsFile,
        exportMemoryLogs,
        exportLogHistory,
        fetchLogs,
        loadLogHistory,
        initLogListeners,
        resetLogs,

        // Formatting Helpers
        getLevelBadgeClass,
        getProviderBadgeClass,
        normalizeProviderName,
    }
}

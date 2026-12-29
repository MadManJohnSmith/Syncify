<template>
  <div class="h-full flex flex-col bg-base overflow-hidden">
    <!-- Cabecera de página compartida (PageHeader). -->
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.logs"
        eyebrow="System"
        title="Logs"
      >
        <template #badges>
          <AppBadge
            v-if="enrichmentStatus"
            :tone="enrichmentStatus.is_paused ? 'warn' : 'ok'"
            :live="!enrichmentStatus.is_paused"
          >
            {{ enrichmentStatus.is_paused ? 'Enrichment Paused' : 'Enrichment Active' }}
          </AppBadge>
          <AppBadge
            v-if="loggingStatus?.file_logging_active"
            tone="ok"
            live
            :title="loggingStatus.active_log_file_path || 'Rotating file logging active'"
          >
            File Logging Active
          </AppBadge>
          <AppBadge tone="accent">{{ filteredLogs.length }} / {{ logs.length }} logs</AppBadge>
        </template>
        <template #subtitle>
          <span>Structured diagnostic events across workers, sync engines, and audio output</span>
          <span v-if="enrichmentStatus" class="ml-2 font-mono tabular-nums">
            · Pending: <strong class="text-ink">{{ enrichmentStatus.pending_count }}</strong>
            · Done: <strong class="text-ink">{{ enrichmentStatus.completed_count }}</strong>
          </span>
        </template>
        <template #actions>
          <!-- C-62: outside the one-line subtitle, which clipped it. -->
          <button
            v-if="loggingStatus?.is_development && loggingStatus.active_log_file_path"
            type="button"
            class="btn btn--compact btn--secondary font-mono"
            data-testid="copy-log-path"
            title="Click to copy active log file path to clipboard"
            @click="copyLogPath"
          >
            <AppIcon :name="ICONS.system.logFile" size="xs" />
            {{ activeLogFileName }}
          </button>
          <!-- Informe de diagnóstico (antes en la cabecera del Dashboard). -->
          <button
            type="button"
            class="btn btn--compact btn--secondary"
            data-testid="export-diagnostic-report"
            :disabled="exportingReport"
            title="Save library, queue, services and accounts figures as a JSON file for diagnosis"
            @click="exportReport"
          >
            <AppIcon :name="ICONS.nav.downloads" size="sm" />
            {{ exportingReport ? 'Exporting…' : 'Export report' }}
          </button>
          <!-- Worker Controls -->
          <button
            v-if="enrichmentStatus"
            @click="toggleWorkerPause"
            class="btn btn--compact btn--secondary"
          >
            <AppIcon :name="enrichmentStatus.is_paused ? ICONS.media.play : ICONS.media.pause" size="sm" />
            {{ enrichmentStatus.is_paused ? 'Resume Worker' : 'Pause Worker' }}
          </button>

          <!-- R15: load history from disk (paginated) -->
          <button
            @click="loadHistoryPage(true)"
            :disabled="historyLoading"
            class="btn btn--compact btn--secondary"
            title="Load the log history stored on disk for the current filters"
          >
            <AppIcon :name="ICONS.status.history" size="sm" />
            {{ historyLoading ? 'Loading…' : 'Load History' }}
          </button>

          <!-- R15: load the next (older) history page -->
          <button
            v-if="historyHasMore"
            @click="loadHistoryPage(false)"
            :disabled="historyLoading"
            class="btn btn--compact btn--secondary"
            :title="`Load older history (${historyShownCount} of ${historyTotal} loaded)`"
          >
            <AppIcon :name="ICONS.nav.expand" size="sm" />
            Load Older
          </button>

          <!-- Auto-scroll Toggle -->
          <button
            @click="toggleAutoScroll"
            class="btn btn--icon btn--secondary"
            :class="autoScroll && 'logs-autoscroll-active'"
            :aria-pressed="autoScroll"
            :title="autoScroll ? 'Auto-scroll enabled' : 'Auto-scroll paused'"
            aria-label="Auto-scroll"
          >
            <AppIcon :name="ICONS.action.followLine" size="sm" />
          </button>

          <!-- Copy Logs -->
          <button
            @click="handleCopy"
            class="btn btn--icon btn--secondary"
            title="Copy displayed logs"
            aria-label="Copy displayed logs"
          >
            <AppIcon :name="ICONS.action.copy" size="sm" />
          </button>

          <!-- Export Log File -->
          <button
            @click="handleExport"
            class="btn btn--compact btn--secondary"
            title="Export the log history (disk) for the current filters to a file"
          >
            <AppIcon :name="ICONS.nav.downloads" size="sm" />
            Export
          </button>

          <!-- Clear Logs -->
          <button
            @click="handleClear"
            class="btn btn--compact btn--danger"
            title="Clear system and console logs"
          >
            <AppIcon :name="ICONS.action.clearAll" size="sm" />
            Clear logs
          </button>
        </template>
      </PageHeader>

      <!-- Filtros: estándar de la tarjeta de 06 · Downloads (FilterBar). -->
      <FilterBar
        v-model="filterLevel"
        v-model:query="searchQuery"
        :options="levelTabs"
        label="Log level"
        searchable
        search-placeholder="Search logs & events..."
        search-label="Search logs: message, module, provider or level"
        search-width="16rem"
        :more-count="activeMoreFilters"
        @clear-more="clearMoreFilters"
      >
        <template #more>
          <label>
            <span>Module</span>
            <select
              v-model="filterProvider"
              aria-label="Filter by module"
              data-testid="log-module-filter"
              class="filter-field"
            >
              <option value="all">All Modules</option>
              <option value="spotify">Spotify</option>
              <option value="qobuz">Qobuz</option>
              <option value="tidal">Tidal</option>
              <option value="deezer">Deezer</option>
              <option value="apple">Apple Music</option>
              <option value="soundcloud">SoundCloud</option>
              <option value="musicbrainz">MusicBrainz</option>
              <option value="lastfm">Last.fm</option>
              <option value="downloads">Downloads</option>
              <option value="lyrics">Lyrics</option>
              <option value="enrichment">Enrichment</option>
              <option value="worker">Worker</option>
              <option value="database">Database</option>
              <option value="filesystem">Filesystem</option>
              <option value="security">Security</option>
              <option value="library">Library</option>
              <option value="system">System</option>
            </select>
          </label>
          <!-- R15: history date range (read back from the rotating files on disk) -->
          <label>
            <span>History from</span>
            <input v-model="historyFrom" type="date" aria-label="History from date" class="filter-field">
          </label>
          <label>
            <span>History to</span>
            <input v-model="historyTo" type="date" aria-label="History to date" class="filter-field">
          </label>
        </template>
      </FilterBar>
    </div>

    <!-- Logs Console Output -->
    <div class="page-body flex-1 min-h-0 flex flex-col">
    <ScrollRegion
      :ref="setLogContainerRef"
      label="System logs"
      @scroll="handleScroll"
      class="flex-1 min-h-0 overflow-y-auto custom-scrollbar rounded-xl border border-line bg-surface font-mono text-sm"
    >
      <!-- Initial Loading State -->
      <SkeletonRows v-if="isLoadingLogs" :count="10" label="Loading system logs…" />

      <!-- Honest Empty State -->
      <div v-else-if="filteredLogs.length === 0" class="py-16 flex items-center justify-center font-sans">
        <EmptyState
          v-if="logs.length === 0"
          :icon="ICONS.nav.logs"
          title="No system logs recorded"
          hint="Native events and operations will appear here in real-time."
        />
        <EmptyState
          v-else
          kind="filtered"
          title="No logs match these filters"
          hint="No audit logs match the current filter or search criteria."
        />
      </div>

      <!-- Live Logs List (virtualized via useVirtualWindow) -->
      <div
        v-else
        data-testid="logs-virtual-spacer"
        :style="{ height: virtualTotalHeight + 'px', position: 'relative', width: '100%' }"
      >
        <div
          class="divide-y divide-line/60 bg-lowest/40"
          :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }"
        >
          <div 
            v-for="log in visibleLogs" 
            :key="log.id"
            data-testid="log-row"
            :style="{ minHeight: getLogRowHeight(log) + 'px' }"
            class="flex flex-col hover:bg-elevated px-3.5 py-2.5 transition-colors group box-border"
          >
            <div class="flex items-start gap-3.5">
              <!-- Timestamp -->
              <span class="text-ink-2 shrink-0 w-20 text-xs tabular-nums select-none">{{ log.time }}</span>

              <!-- Level Badge -->
              <span 
                class="font-bold shrink-0 w-18 text-label-sm px-2 py-0.5 rounded text-center uppercase tracking-wide select-none"
                :class="getLevelBadgeClass(log.level)"
              >
                {{ log.level }}
              </span>

              <!-- Provider Badge -->
              <span 
                class="shrink-0 text-xs px-2 py-0.5 rounded font-semibold flex items-center gap-1 select-none"
                :class="getProviderBadgeClass(log.provider)"
              >
                {{ log.provider }}
              </span>

              <!-- Category/Scope -->
              <span v-if="log.category && log.category !== log.provider" class="text-accent-ink shrink-0 text-xs font-medium">
                [{{ log.category }}]
              </span>

              <!-- Message -->
              <span class="select-text text-ink-2 group-hover:text-ink flex-1 break-all leading-relaxed">
                {{ log.message }}
              </span>

              <!-- Expandable details toggle if details exist -->
              <button 
                v-if="log.details && Object.keys(log.details).length > 0"
                @click="toggleDetails(log.id)"
                data-testid="log-details-toggle"
                class="inline-flex min-h-8 min-w-8 items-center justify-center rounded text-ink-3 hover:bg-elevated hover:text-ink text-xs select-none"
                title="Toggle payload details"
              >
                <span class="material-symbols-outlined text-[14px]">
                  {{ expandedLogs.has(log.id) ? 'expand_less' : 'expand_more' }}
                </span>
              </button>
            </div>

            <!-- Expanded Payload Details Viewer -->
            <ScrollRegion
              v-if="expandedLogs.has(log.id) && log.details"
              label="Log payload details"
              data-testid="log-details"
              class="mt-2 ml-20 p-2.5 rounded bg-lowest border border-line text-xs text-ok overflow-x-auto"
            >
              <pre>{{ formatLogDetails(log.details) }}</pre>
            </ScrollRegion>
          </div>
        </div>
      </div>
    </ScrollRegion>
    </div>
  </div>
</template>

<script setup lang="ts">
import { matchesQuery } from '@/utils/searchText'
import PageHeader from '@/components/ui/PageHeader.vue'
import { exportDiagnosticReport } from '@/utils/diagnosticReport'
import AppBadge from '@/components/ui/AppBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import ScrollRegion from '@/components/ui/ScrollRegion.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ref, computed, onMounted, nextTick, watch } from 'vue'
import { getEnrichmentStatus, pauseEnrichmentWorker, resumeEnrichmentWorker, type EnrichmentStatus } from '../api/library'
import { getLoggingStatus, type LoggingStatus } from '@/api/logs'
import { useLogs, type LogEntry } from '@/composables/useLogs'
import { confirmDestructive } from '@/composables/useToast'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { useToast } from '@/composables/useToast'
import { formatActionError, reportActionError } from '@/composables/useActionError'
import FilterBar, { type FilterOption } from '@/components/ui/FilterBar.vue'
import { ICONS } from '@/design/icons'
import { copyText } from '@/utils/clipboard'

const toast = useToast()
const isLoadingLogs = ref(true)
const searchQuery = ref('')
const filterLevel = ref<string>('all')
const filterProvider = ref<string>('all')

// Niveles como píldoras del estándar de filtros; el recuento es del búfer en
// memoria. SUCCESS solo vive en memoria: Load History / Export no lo filtran.
const LEVELS: Array<{ value: string; label: string; icon: FilterOption['icon']; title?: string }> = [
  { value: 'all', label: 'All Levels', icon: ICONS.system.batches },
  { value: 'error', label: 'Errors', icon: ICONS.status.error },
  { value: 'warn', label: 'Warnings', icon: ICONS.status.warning },
  { value: 'info', label: 'Info', icon: ICONS.status.info },
  {
    value: 'success',
    label: 'Success',
    icon: ICONS.status.success,
    title: 'SUCCESS entries only live in the in-memory buffer (they are never written to disk), so Load History and Export are not filtered by this level',
  },
  { value: 'debug', label: 'Debug', icon: ICONS.status.debug },
  { value: 'trace', label: 'Trace', icon: ICONS.status.trace },
]
const levelTabs = computed<FilterOption[]>(() => {
  const counts = new Map<string, number>()
  for (const log of logs.value) {
    const level = (log.level || '').toLowerCase()
    counts.set(level, (counts.get(level) ?? 0) + 1)
  }
  return LEVELS.map(l => ({
    value: l.value,
    label: l.label,
    icon: l.icon,
    title: l.title,
    count: l.value === 'all' ? logs.value.length : counts.get(l.value) ?? 0,
    testid: `log-level-${l.value}`,
  }))
})
const autoScroll = ref(true)

function setLogContainerRef(inst: unknown) {
  logContainerRef.value = inst instanceof HTMLElement
    ? inst
    : (inst as { el?: HTMLElement | null } | null)?.el ?? null
}
const enrichmentStatus = ref<EnrichmentStatus | null>(null)
const loggingStatus = ref<LoggingStatus | null>(null)
const expandedLogs = ref<Set<string>>(new Set())

const BASE_LOG_ROW_HEIGHT = 52
const LOG_VIRTUAL_OVERSCAN = 8
const LOG_MESSAGE_CHARS_PER_LINE = 110
const LOG_MESSAGE_LINE_HEIGHT = 22
const EXPANDED_DETAILS_CHROME_PX = 38
const EXPANDED_DETAILS_LINE_HEIGHT_PX = 16

function formatLogDetails(details: unknown): string {
  try {
    return JSON.stringify(details, null, 2)
  } catch {
    return String(details)
  }
}

function getLogRowHeight(log: LogEntry): number {
  const msgLen = log.message ? log.message.length : 0
  const extraMessageLines = msgLen > LOG_MESSAGE_CHARS_PER_LINE
    ? Math.ceil(msgLen / LOG_MESSAGE_CHARS_PER_LINE) - 1
    : 0
  let height = BASE_LOG_ROW_HEIGHT + extraMessageLines * LOG_MESSAGE_LINE_HEIGHT
  if (expandedLogs.value.has(log.id) && log.details) {
    const lineCount = formatLogDetails(log.details).split('\n').length
    height += EXPANDED_DETAILS_CHROME_PX + lineCount * EXPANDED_DETAILS_LINE_HEIGHT_PX
  }
  return height
}

const activeLogFileName = computed(() => {
  if (!loggingStatus.value?.active_log_file_path) return 'syncify-dev.log'
  const parts = loggingStatus.value.active_log_file_path.split(/[/\\]/)
  return parts[parts.length - 1] || 'syncify-dev.log'
})

async function copyLogPath() {
  if (!loggingStatus.value?.active_log_file_path) return
  try {
    await copyText(loggingStatus.value.active_log_file_path)
    toast.success('Path Copied', 'Log file path copied to clipboard')
  } catch {
    toast.error('Copy Failed', 'Could not copy the log file path to clipboard')
  }
}

// Use singleton global logs state
const {
  logs,
  clearLogs,
  copyLogs,
  loadLogHistory,
  exportLogHistory,
  getLevelBadgeClass,
  getProviderBadgeClass,
  fetchLogs
} = useLogs()

// ── R15: on-disk history state ──────────────────────────────────────────────
const historyFrom = ref('')
const historyTo = ref('')

/** C-54: how many of the filters behind "Filters (n)" are in use. */
const activeMoreFilters = computed(
  () => [filterProvider.value !== 'all', !!historyFrom.value, !!historyTo.value].filter(Boolean).length,
)

function clearMoreFilters(): void {
  filterProvider.value = 'all'
  historyFrom.value = ''
  historyTo.value = ''
}
const historyLoading = ref(false)
const historyOffset = ref(0)
const historyTotal = ref(0)
const historyHasMore = ref(false)
const historyShownCount = ref(0)

/** Filters shared by the history loader and the exporter. */
function currentHistoryFilters() {
  return {
    from: historyFrom.value || undefined,
    to: historyTo.value || undefined,
    // R15: SUCCESS only exists in the in-memory buffer (FileLogLayer writes
    // ERROR/WARN/INFO/DEBUG/TRACE to disk), so it is never forwarded to the
    // on-disk history: read_log_history would always match 0 entries.
    level: filterLevel.value !== 'all' && filterLevel.value !== 'success' ? filterLevel.value : undefined,
    query: searchQuery.value.trim() || undefined,
  }
}

/** Loads a page of the on-disk log history (reset = first page). */
async function loadHistoryPage(reset: boolean) {
  if (historyLoading.value) return
  historyLoading.value = true
  try {
    const offset = reset ? 0 : historyOffset.value
    const page = await loadLogHistory({ ...currentHistoryFilters(), offset })
    historyOffset.value = offset + page.entries.length
    historyTotal.value = page.total
    historyHasMore.value = page.hasMore
    historyShownCount.value = reset ? page.entries.length : historyOffset.value
    if (reset) {
      toast.info('History Loaded', `${page.total} entries match the current filters on disk`)
    }
  } catch (e) {
    console.error('Failed to load log history:', e)
    toast.error('History Load Failed', 'Could not read the log history from disk')
  } finally {
    historyLoading.value = false
  }
}

/** Exports the filtered on-disk history; the native dialog only picks the destination path. */
async function exportHistory() {
  await exportLogHistory(currentHistoryFilters())
}

const filteredLogs = computed(() => {
  return logs.value.filter(log => {
    // Level filter
    if (filterLevel.value !== 'all') {
      const targetLevel = filterLevel.value.toLowerCase()
      const currentLevel = (log.level || '').toLowerCase()
      if (currentLevel !== targetLevel) return false
    }

    // Provider / Module filter
    if (filterProvider.value !== 'all') {
      const p = filterProvider.value.toLowerCase()
      const logProv = (log.provider || '').toLowerCase()
      const logCat = (log.category || '').toLowerCase()
      const logRaw = (log.rawCategory || '').toLowerCase()
      const matches = logProv.includes(p) || logCat.includes(p) || logRaw.includes(p)
      if (!matches) return false
    }

    // Search query
    if (!matchesQuery(searchQuery.value, log.message, log.category, log.provider, log.level)) return false

    return true
  })
})

const {
  containerRef: logContainerRef,
  totalHeight: virtualTotalHeight,
  offsetY: virtualOffsetY,
  visibleItems: visibleLogs,
  handleScroll: handleVirtualScroll,
  reset: resetVirtualScroll,
} = useVirtualWindow(filteredLogs, {
  rowHeight: BASE_LOG_ROW_HEIGHT,
  rowHeightFor: (index) => {
    const log = filteredLogs.value[index]
    return log ? getLogRowHeight(log) : BASE_LOG_ROW_HEIGHT
  },
  overscan: LOG_VIRTUAL_OVERSCAN,
  initialViewportHeight: 800,
  emptyViewportHeight: 800,
})

watch([filterLevel, filterProvider, searchQuery], () => {
  resetVirtualScroll()
})

function toggleDetails(id: string) {
  if (expandedLogs.value.has(id)) {
    expandedLogs.value.delete(id)
  } else {
    expandedLogs.value.add(id)
  }
}

function toggleAutoScroll() {
  autoScroll.value = !autoScroll.value
  if (autoScroll.value) {
    resetVirtualScroll()
  }
}

function handleScroll(event: Event) {
  handleVirtualScroll(event)
  if (!logContainerRef.value) return
  // If user scrolls down/away from top (since logs are unshifted to top, scrollTop > 30px means user is reviewing history)
  if (logContainerRef.value.scrollTop > 30) {
    if (autoScroll.value) {
      autoScroll.value = false
    }
  } else if (logContainerRef.value.scrollTop <= 5) {
    if (!autoScroll.value) {
      autoScroll.value = true
    }
  }
}

// Watch logs changes and auto-scroll to top if enabled
watch(() => [logs.value.length, logs.value[0]?.id], () => {
  if (autoScroll.value) {
    nextTick(() => {
      resetVirtualScroll()
    })
  }
})

async function handleClear() {
  const confirmed = await confirmDestructive(
    'Clear displayed logs, saved session logs, and the backend log buffer? This cannot be undone.',
    {
      title: 'Clear logs',
      confirmLabel: 'Clear logs',
    },
  )
  if (confirmed !== true) return
  await clearLogs()
}

async function handleCopy() {
  await copyLogs(filteredLogs.value)
}

async function handleExport() {
  await exportHistory()
}

async function fetchStatus() {
  try {
    enrichmentStatus.value = await getEnrichmentStatus()
  } catch (e) {
    console.error('Failed to fetch enrichment status:', e)
  }
  try {
    loggingStatus.value = await getLoggingStatus()
  } catch (e) {
    console.error('Failed to fetch logging status:', e)
  }
}

async function toggleWorkerPause() {
  if (!enrichmentStatus.value) return
  const wasPaused = enrichmentStatus.value.is_paused
  try {
    if (wasPaused) {
      await resumeEnrichmentWorker()
    } else {
      await pauseEnrichmentWorker()
    }
    await fetchStatus()
  } catch (e) {
    reportActionError({
      title: wasPaused ? 'Could not resume enrichment worker' : 'Could not pause enrichment worker',
      error: e,
      context: 'Failed to toggle enrichment worker:',
      retry: () => toggleWorkerPause(),
    })
  }
}

onMounted(async () => {
  isLoadingLogs.value = true
  try {
    await Promise.all([
      fetchStatus(),
      fetchLogs({ limit: 500 })
    ])
  } catch (e) {
    console.error('Failed to initialize logs view:', e)
  } finally {
    isLoadingLogs.value = false
  }
})

const exportingReport = ref(false)
async function exportReport(): Promise<void> {
  if (exportingReport.value) return
  exportingReport.value = true
  try {
    const result = await exportDiagnosticReport()
    if (result.status === 'saved') toast.success('Report exported', `${result.bytes} bytes → ${result.path}`)
  } catch (e) {
    console.error('Failed to export the diagnostic report:', e)
    toast.error('Export failed', formatActionError(e))
  } finally {
    exportingReport.value = false
  }
}
</script>

<style scoped>
.logs-autoscroll-active {
  border-color: var(--accent);
  color: var(--accent-ink);
}
</style>

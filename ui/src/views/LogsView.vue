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
          <!-- 1) Auto-scroll Toggle -->
          <button
            type="button"
            @click="toggleAutoScroll"
            class="btn btn--icon btn--secondary"
            :class="autoScroll && 'logs-autoscroll-active'"
            :aria-pressed="autoScroll"
            :title="autoScroll ? 'Auto-scroll enabled' : 'Auto-scroll paused'"
            aria-label="Auto-scroll"
          >
            <AppIcon :name="ICONS.action.followLine" size="sm" />
          </button>

          <!-- 2) R15: load history from disk (paginated) -->
          <button
            type="button"
            @click="loadHistoryPage(true)"
            :disabled="historyLoading"
            class="btn btn--compact btn--secondary"
            title="Load the log history stored on disk for the current filters"
          >
            <AppIcon :name="ICONS.status.history" size="sm" />
            {{ historyLoading ? 'Loading…' : 'Load History' }}
          </button>

          <!-- 3) Export logs (.txt) + Diagnostic report (JSON) split menu -->
          <SplitActionButton
            testid="export-logs"
            button-class="btn btn--compact btn--secondary"
            title="Export filtered log history (.txt) to a file"
            menu-label="More export options"
            :options="exportOptions"
            @primary="handleExport"
            @choose="handleExportOption"
          >
            <AppIcon :name="ICONS.sync.export" size="sm" />
            Export logs
          </SplitActionButton>

          <!-- 4) Secondary actions overflow menu -->
          <div ref="moreMenuRoot" class="relative">
            <button
              ref="moreMenuTrigger"
              type="button"
              class="btn btn--icon btn--ghost"
              data-testid="logs-more-actions"
              aria-label="More log actions"
              title="More log actions"
              aria-haspopup="dialog"
              :aria-expanded="moreMenuOpen"
              @click="moreMenuOpen = !moreMenuOpen"
            >
              <AppIcon :name="ICONS.nav.rowMenu" size="sm" />
            </button>
            <PopoverPanel
              v-model:open="moreMenuOpen"
              title="Log actions"
              side="bottom"
              align="right"
              width="15rem"
              close-label="Close log actions"
            >
              <div class="flex flex-col gap-1">
                <button
                  v-if="enrichmentStatus"
                  type="button"
                  data-testid="toggle-worker-pause"
                  class="logs-menu-item"
                  @click="handleMenuWorkerToggle"
                >
                  <AppIcon :name="enrichmentStatus.is_paused ? ICONS.media.play : ICONS.media.pause" size="sm" />
                  <span>{{ enrichmentStatus.is_paused ? 'Resume Worker' : 'Pause Worker' }}</span>
                </button>
                <button
                  type="button"
                  data-testid="copy-displayed-logs"
                  aria-label="Copy displayed logs"
                  class="logs-menu-item"
                  @click="handleMenuCopy"
                >
                  <AppIcon :name="ICONS.action.copy" size="sm" />
                  <span>Copy displayed logs</span>
                </button>
                <button
                  v-if="loggingStatus?.is_development && loggingStatus.active_log_file_path"
                  type="button"
                  data-testid="copy-log-path"
                  :title="loggingStatus.active_log_file_path"
                  class="logs-menu-item"
                  @click="handleMenuCopyLogPath"
                >
                  <AppIcon :name="ICONS.system.logFile" size="sm" />
                  <span class="truncate">Copy log file path ({{ activeLogFileName }})</span>
                </button>
                <button
                  type="button"
                  data-testid="clear-logs"
                  class="logs-menu-item logs-menu-item--danger"
                  @click="handleMenuClear"
                >
                  <AppIcon :name="ICONS.action.clearAll" size="sm" />
                  <span>Clear logs</span>
                </button>
              </div>
            </PopoverPanel>
          </div>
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
        <template #controls>
          <button
            v-if="activeModuleLabel"
            type="button"
            data-testid="active-filter-chip-module"
            class="logs-active-chip"
            :class="activeModuleChipClass"
            :aria-label="`Remove Module: ${activeModuleLabel} filter`"
            @click="filterProvider = 'all'"
          >
            <span>Module: {{ activeModuleLabel }}</span>
            <AppIcon :name="ICONS.nav.close" size="xs" />
          </button>
          <button
            v-if="historyFrom"
            type="button"
            data-testid="active-filter-chip-from"
            class="logs-active-chip logs-active-chip--neutral"
            :aria-label="`Remove History from ${historyFrom} filter`"
            @click="historyFrom = ''"
          >
            <span>From: {{ historyFrom }}</span>
            <AppIcon :name="ICONS.nav.close" size="xs" />
          </button>
          <button
            v-if="historyTo"
            type="button"
            data-testid="active-filter-chip-to"
            class="logs-active-chip logs-active-chip--neutral"
            :aria-label="`Remove History to ${historyTo} filter`"
            @click="historyTo = ''"
          >
            <span>To: {{ historyTo }}</span>
            <AppIcon :name="ICONS.nav.close" size="xs" />
          </button>
        </template>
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
              <option
                v-for="mod in MODULE_OPTIONS"
                :key="mod.value"
                :value="mod.value"
              >
                {{ mod.label }}
              </option>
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
    <div class="page-body flex-1 min-h-0 flex flex-col gap-3">
    <ErrorMessage
      v-if="!isLoadingLogs && showRefreshErrorBanner"
      variant="card"
      data-testid="logs-refresh-error"
      :title="loadError ? 'Could not refresh system logs' : 'Could not refresh logging status'"
      :message="loadError
        ? 'Showing previously loaded logs. Check that the desktop service is running and try again.'
        : 'Some logging or worker status details could not be loaded.'"
      :detail="activeErrorDetail"
      retry-label="Retry"
      retry-testid="logs-refresh-retry"
      @retry="reloadLogs"
    />
    <div
      v-if="filterLevel === 'success'"
      role="status"
      data-testid="logs-success-scope-notice"
      class="logs-scope-notice"
    >
      <div class="flex items-center gap-2 min-w-0 text-xs text-ink">
        <AppIcon :name="ICONS.status.info" size="sm" class="text-warn shrink-0" />
        <span class="truncate">Success entries live in memory only. Disk history and .txt exports ignore the Success filter.</span>
      </div>
      <div class="flex items-center gap-2 shrink-0">
        <button
          type="button"
          data-testid="success-notice-switch-all"
          class="logs-scope-notice__action"
          @click="filterLevel = 'all'"
        >
          Switch to All Levels
        </button>
        <button
          type="button"
          data-testid="success-notice-export-memory"
          class="logs-scope-notice__action"
          :disabled="filteredLogs.length === 0"
          :title="filteredLogs.length === 0 ? 'No in-memory Success entries to export' : 'Export current in-memory Success rows to a .txt file'"
          @click="handleExportMemoryRows"
        >
          Export memory rows
        </button>
      </div>
    </div>
    <ScrollRegion
      :ref="setLogContainerRef"
      label="System logs"
      @scroll="handleScroll"
      class="flex-1 min-h-0 overflow-y-auto custom-scrollbar rounded-xl border border-line bg-surface font-mono text-sm"
    >
      <!-- Initial Loading State -->
      <SkeletonRows v-if="isLoadingLogs" :count="10" label="Loading system logs…" />

      <!-- Initial Load Failure State -->
      <div
        v-else-if="loadError && logs.length === 0"
        data-testid="logs-load-error"
        class="h-full min-h-72 flex items-center justify-center p-6 font-sans"
      >
        <ErrorMessage
          variant="block"
          title="Could not load system logs"
          message="The backend log buffer could not be reached. Check that the desktop service is running and try again."
          :detail="loadError"
          retry-label="Retry"
          retry-testid="logs-load-retry"
          @retry="reloadLogs"
        />
      </div>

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
          action-label="Clear filters"
          @action="clearAllFilters"
        />
      </div>

      <!-- Live Logs List (virtualized via useVirtualWindow) -->
      <template v-else>
      <div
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
      <div
        v-if="historyHasMore"
        data-testid="logs-load-older-bar"
        class="flex items-center justify-between gap-3 border-t border-line bg-surface px-4 py-3 font-sans"
      >
        <span class="text-xs text-ink-2 tabular-nums">
          Loaded {{ historyShownCount }} of {{ historyTotal }}{{ activeModuleLabel ? ` ${activeModuleLabel}` : '' }} history entries from disk
        </span>
        <button
          type="button"
          data-testid="load-older-logs"
          :disabled="historyLoading"
          class="btn btn--compact btn--secondary"
          :title="`Load older history (${historyShownCount} of ${historyTotal} loaded)`"
          @click="loadHistoryPage(false)"
        >
          <AppIcon :name="ICONS.nav.expand" size="sm" />
          {{ historyLoading ? 'Loading…' : 'Load Older' }}
        </button>
      </div>
      </template>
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
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import PopoverPanel from '@/components/ui/PopoverPanel.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import ScrollRegion from '@/components/ui/ScrollRegion.vue'
import SplitActionButton, { type SplitActionOption } from '@/components/ui/SplitActionButton.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ref, computed, onMounted, onBeforeUnmount, nextTick, watch } from 'vue'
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

const MODULE_OPTIONS: ReadonlyArray<{ value: string; label: string }> = [
  { value: 'spotify', label: 'Spotify' },
  { value: 'qobuz', label: 'Qobuz' },
  { value: 'tidal', label: 'Tidal' },
  { value: 'deezer', label: 'Deezer' },
  { value: 'apple', label: 'Apple Music' },
  { value: 'soundcloud', label: 'SoundCloud' },
  { value: 'musicbrainz', label: 'MusicBrainz' },
  { value: 'lastfm', label: 'Last.fm' },
  { value: 'downloads', label: 'Downloads' },
  { value: 'lyrics', label: 'Lyrics' },
  { value: 'enrichment', label: 'Enrichment' },
  { value: 'worker', label: 'Worker' },
  { value: 'database', label: 'Database' },
  { value: 'filesystem', label: 'Filesystem' },
  { value: 'security', label: 'Security' },
  { value: 'library', label: 'Library' },
  { value: 'system', label: 'System' },
]

const activeModuleLabel = computed(() => {
  if (filterProvider.value === 'all') return ''
  return MODULE_OPTIONS.find(m => m.value === filterProvider.value)?.label ?? filterProvider.value
})

const activeModuleChipClass = computed(() => {
  if (!activeModuleLabel.value) return 'logs-active-chip--neutral'
  const badgeClass = getProviderBadgeClass(activeModuleLabel.value)
  if (badgeClass.includes('border-line')) {
    return 'logs-active-chip--neutral'
  }
  return badgeClass
})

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
const statusError = ref<string | null>(null)
const expandedLogs = ref<Set<string>>(new Set())

const moreMenuOpen = ref(false)
const moreMenuRoot = ref<HTMLElement | null>(null)
const moreMenuTrigger = ref<HTMLButtonElement | null>(null)

function onOutsideMoreMenuPointer(event: PointerEvent) {
  if (!moreMenuRoot.value?.contains(event.target as Node)) {
    moreMenuOpen.value = false
  }
}

watch(moreMenuOpen, async (open) => {
  if (open) {
    document.addEventListener('pointerdown', onOutsideMoreMenuPointer)
    await nextTick()
    moreMenuRoot.value?.querySelector<HTMLElement>('.popover-body button')?.focus()
  } else {
    document.removeEventListener('pointerdown', onOutsideMoreMenuPointer)
    if (document.activeElement === document.body || moreMenuRoot.value?.contains(document.activeElement)) {
      moreMenuTrigger.value?.focus()
    }
  }
})

onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onOutsideMoreMenuPointer)
})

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
  loadError,
  clearLogs,
  copyLogs,
  exportMemoryLogs,
  loadLogHistory,
  exportLogHistory,
  getLevelBadgeClass,
  getProviderBadgeClass,
  normalizeProviderName,
  fetchLogs
} = useLogs()

const activeErrorDetail = computed(() => loadError.value || statusError.value || undefined)
const showRefreshErrorBanner = computed(
  () => (logs.value.length > 0 && Boolean(loadError.value || statusError.value))
    || (logs.value.length === 0 && !loadError.value && Boolean(statusError.value)),
)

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

function clearAllFilters(): void {
  filterLevel.value = 'all'
  searchQuery.value = ''
  clearMoreFilters()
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
    module: filterProvider.value !== 'all' ? filterProvider.value : undefined,
    query: searchQuery.value.trim() || undefined,
  }
}

watch([filterProvider, filterLevel, searchQuery, historyFrom, historyTo], () => {
  historyOffset.value = 0
  historyTotal.value = 0
  historyShownCount.value = 0
  historyHasMore.value = false
})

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
      const normalizedFilter = normalizeProviderName(filterProvider.value).toLowerCase()
      const logProv = (log.provider || '').toLowerCase()
      const logCat = (log.category || '').toLowerCase()
      const logRaw = (log.rawCategory || '').toLowerCase()
      const matches =
        logProv.includes(p)
        || logProv.includes(normalizedFilter)
        || logCat.includes(p)
        || logCat.includes(normalizedFilter)
        || logRaw.includes(p)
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

function handleExportMemoryRows() {
  exportMemoryLogs(filteredLogs.value, {
    level: filterLevel.value !== 'all' ? filterLevel.value : undefined,
    module: filterProvider.value !== 'all' ? filterProvider.value : undefined,
  })
}

const exportOptions = computed<SplitActionOption[]>(() => [
  {
    id: 'txt',
    label: 'Export filtered logs (.txt)',
    description: 'Plain text log lines matching current filters',
  },
  {
    id: 'report',
    testid: 'export-diagnostic-report',
    label: exportingReport.value ? 'Exporting diagnostic report…' : 'Export diagnostic report (JSON)',
    description: 'Full structured bundle with system metadata',
    disabled: exportingReport.value,
  },
])

function handleExportOption(optionId: string) {
  if (optionId === 'report') {
    void exportReport()
    return
  }
  void handleExport()
}

function handleMenuWorkerToggle() {
  moreMenuOpen.value = false
  void toggleWorkerPause()
}

function handleMenuCopy() {
  moreMenuOpen.value = false
  void handleCopy()
}

function handleMenuCopyLogPath() {
  moreMenuOpen.value = false
  void copyLogPath()
}

function handleMenuClear() {
  moreMenuOpen.value = false
  void handleClear()
}

async function fetchStatus() {
  const errors: string[] = []
  try {
    enrichmentStatus.value = await getEnrichmentStatus()
  } catch (e) {
    console.error('Failed to fetch enrichment status:', e)
    errors.push(`Enrichment status: ${formatActionError(e)}`)
  }
  try {
    loggingStatus.value = await getLoggingStatus()
  } catch (e) {
    console.error('Failed to fetch logging status:', e)
    errors.push(`Logging status: ${formatActionError(e)}`)
  }
  statusError.value = errors.length > 0 ? errors.join('\n') : null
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

async function reloadLogs() {
  if (logs.value.length === 0) {
    isLoadingLogs.value = true
  }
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
}

onMounted(() => {
  void reloadLogs()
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
.logs-menu-item {
  display: flex;
  width: 100%;
  align-items: center;
  gap: var(--space-2);
  min-height: var(--target-min);
  padding: 0 var(--space-2);
  border-radius: var(--radius-md);
  font-size: 12px;
  font-weight: 500;
  color: var(--text-1);
  text-align: left;
  transition: background-color var(--motion-fast) var(--motion-ease), color var(--motion-fast) var(--motion-ease);
}
.logs-menu-item:hover {
  background: var(--surface-2);
}
.logs-menu-item:focus-visible {
  outline: var(--focus-outline);
  outline-offset: var(--focus-outline-offset);
  box-shadow: var(--focus-ring);
}
.logs-menu-item--danger {
  color: var(--error);
}
.logs-menu-item--danger:hover {
  background: color-mix(in srgb, var(--error) 12%, transparent);
}
.logs-active-chip {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  min-height: var(--target-min);
  padding: 0 var(--space-3);
  border-radius: var(--radius-md);
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--motion-fast) var(--motion-ease), border-color var(--motion-fast) var(--motion-ease), color var(--motion-fast) var(--motion-ease);
}
.logs-active-chip--neutral {
  background: var(--surface-2);
  border: 1px solid var(--border-control);
  color: var(--text-1);
}
.logs-active-chip:hover {
  border-color: color-mix(in srgb, var(--accent) 50%, transparent);
}
.logs-active-chip:focus-visible {
  outline: var(--focus-outline);
  outline-offset: var(--focus-outline-offset);
  box-shadow: var(--focus-ring);
}
.logs-scope-notice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-3);
  border-radius: var(--radius-md);
  background: color-mix(in srgb, var(--warn) 10%, transparent);
  border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
  flex-shrink: 0;
}
.logs-scope-notice__action {
  display: inline-flex;
  align-items: center;
  min-height: var(--target-min);
  padding: 0 var(--space-2);
  border-radius: var(--radius-sm);
  font-size: 12px;
  font-weight: 600;
  color: var(--warn);
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--motion-fast) var(--motion-ease);
}
.logs-scope-notice__action:hover:not(:disabled) {
  background: color-mix(in srgb, var(--warn) 15%, transparent);
}
.logs-scope-notice__action:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.logs-scope-notice__action:focus-visible {
  outline: var(--focus-outline);
  outline-offset: var(--focus-outline-offset);
  box-shadow: var(--focus-ring);
}
</style>

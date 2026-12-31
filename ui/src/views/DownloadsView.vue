<template>
  <div class="downloads-page h-full flex flex-col overflow-hidden bg-base text-ink">
    <div class="downloads-header page-top">
      <PageHeader
        :icon="ICONS.nav.downloads"
        eyebrow="Sync & Transfer"
        title="Downloads"
        subtitle="Progress, problems and history of everything you have queued"
      >
        <template #badges>
          <AppBadge tone="accent" data-testid="queue-total">{{ statsTotalCount.toLocaleString() }} Tracks</AppBadge>
          <span class="inline-flex items-center gap-2" data-testid="queue-counts" role="group" aria-label="Queue summary">
            <StatusPill icon="sync" label="Active" :value="activeCount" title="Active downloads" />
            <StatusPill icon="schedule" icon-class="text-warn" label="Queued" :value="queuedTotal" title="Queued tracks" />
            <StatusPill icon="check_circle" icon-class="text-ok" label="Completed" :value="totalCompletedCount" title="Completed downloads" />
            <StatusPill icon="cancel" icon-class="text-error" label="Failed" :value="totalFailedCount" title="Failed downloads" />
          </span>
        </template>
        <template #actions>
          <div class="downloads-toolbar flex flex-wrap items-center justify-end gap-2">
            <button type="button" data-testid="queue-pause" :class="compactSecondaryButton" :disabled="isProcessing" @click="togglePause">
              <span class="material-symbols-outlined text-[18px]" aria-hidden="true">{{ isPaused ? 'play_arrow' : 'pause' }}</span>
              {{ isPaused ? 'Resume' : 'Pause' }}
            </button>

            <button type="button" data-testid="clear-completed" :class="compactSecondaryButton" :disabled="isProcessing || totalCompletedCount === 0" title="Remove completed rows from the list; downloaded files stay on disk" @click="clearCompleted">
              <span class="material-symbols-outlined text-[18px]" aria-hidden="true">done_all</span>
              Clear completed
            </button>

            <QualitySplitButton testid="download-favorites" :button-class="compactPrimaryButton" @choose="openFavorites">
              <span class="material-symbols-outlined text-[18px]" aria-hidden="true">favorite</span>
              Download Favorites
            </QualitySplitButton>

            <div ref="moreMenuRef" class="relative" @keydown.esc="showSecondaryMenu = false">
              <button type="button" :class="compactSecondaryButton" title="More actions" aria-haspopup="menu" :aria-expanded="showSecondaryMenu" data-testid="more-menu" @click="showSecondaryMenu = !showSecondaryMenu">
                More
                <span class="material-symbols-outlined text-[18px]" aria-hidden="true">more_vert</span>
              </button>
              <div
                v-show="showSecondaryMenu"
                role="menu"
                class="absolute right-0 top-full z-30 mt-1 w-64 rounded-xl border border-line bg-surface py-1 text-xs font-semibold shadow-lg"
                @click="showSecondaryMenu = false"
              >
                <button type="button" role="menuitem" class="more-item" data-testid="open-settings" @click="openSettings('general')">Download folder settings</button>
                <button type="button" role="menuitem" class="more-item" data-testid="open-settings-concurrency" @click="openSettings('sync')">Parallel download settings</button>
                <button type="button" role="menuitem" class="more-item" data-testid="open-settings-quality" @click="openSettings('quality')">Quality settings</button>
                <button type="button" role="menuitem" class="more-item" data-testid="open-settings-naming" @click="openSettings('folders')">Naming and sidecar settings</button>
                <button type="button" role="menuitem" class="more-item" data-testid="clean-missing-rows" :disabled="isProcessing" title="Remove completed queue rows whose file no longer exists (files on disk and the downloads ledger are untouched)" @click="cleanMissingDownloadRows">Clean rows without file</button>
                <button type="button" role="menuitem" class="more-item" data-testid="queue-report-toggle" @click="toggleQueueReport">{{ showQueueReport ? 'Hide queue report' : 'Queue report' }}</button>
                <button type="button" role="menuitem" class="more-item" data-testid="refresh-queue" :disabled="loading" @click="fetchData">Refresh</button>
                <div class="my-1 border-t border-line" role="separator"></div>
                <button type="button" role="menuitem" class="more-item text-error" data-testid="clear-queued" :disabled="isProcessing || queuedCount === 0" @click="clearPendingQueue">Cancel queued downloads</button>
                <button type="button" role="menuitem" class="more-item text-error" data-testid="clear-failed" :disabled="isProcessing || allFailedCount === 0" @click="clearFailed">Clear failed</button>
              </div>
            </div>
          </div>
        </template>
      </PageHeader>

      <!-- App-wide filter standard: the 06 · Downloads filter card (FilterBar). -->
        <FilterBar
          v-model="viewFilter"
          v-model:query="searchQuery"
          :options="filterTabs"
          label="Show"
          searchable
          search-placeholder="Filter queue…"
          search-label="Filter queue: title, artist, album or error"
          search-width="16rem"
        >
          <template #controls>
            <select v-model="jobFilter" data-testid="job-filter" aria-label="Job" class="filter-field">
              <option :value="null">Job: all</option>
              <option v-for="job in downloadJobs" :key="job.id" :value="job.id">{{ jobName(job.id) }}</option>
            </select>
            <select v-model="serviceFilter" data-testid="service-filter" aria-label="Service" class="filter-field">
              <option value="">Service: all</option>
              <option v-for="service in serviceOptions" :key="service" :value="service">{{ formatServiceName(service) }}</option>
            </select>
          </template>
          <template #trailing>
            <span v-if="missingRowsNotice" class="text-xs text-ink-2" data-testid="missing-rows-notice" role="status">{{ missingRowsNotice }}</span>
            <button
              v-if="viewFilter === 'all'"
              type="button"
              data-testid="history-toggle"
              :aria-expanded="!historyCollapsed"
              class="filter-chip"
              :title="historyCollapsed ? 'Show the finished rows again' : 'Hide finished rows and keep only what needs attention'"
              @click="toggleHistory"
            >
              <AppIcon :name="historyCollapsed ? ICONS.nav.expand : ICONS.nav.less" size="xs" />
              {{ historyCollapsed ? 'Show history' : 'Hide history' }}
              <strong class="tabular-nums">{{ historyCount.toLocaleString() }}</strong>
            </button>
          </template>
        </FilterBar>
    </div>

    <MissingDownloadsNotice class="page-body shrink-0" @changed="fetchData" />

    <!-- Stitch 06 KPI & Parallel Workers Strip -->
    <section class="downloads-kpi-grid page-body shrink-0 fluid-gap" aria-label="Queue metrics">
      <div class="rounded-xl border border-line bg-surface fluid-card-pad flex flex-col justify-center gap-1 min-w-0">
        <div class="text-label-sm uppercase tracking-wider text-ink-2">Throughput</div>
        <div
          v-if="activeDownloads.length > 0"
          class="queue-speed-pill flex items-center justify-center gap-2 min-w-[14rem] max-w-full truncate whitespace-nowrap px-3 py-1 rounded-lg border text-xs font-semibold bg-lowest border-line text-ink-2 tabular-nums"
          data-testid="queue-speed"
          title="Current speed and estimated time for the whole queue"
        >
          <span class="material-symbols-outlined text-[15px] text-accent shrink-0" aria-hidden="true">bolt</span>
          <span class="truncate min-w-0">{{ formattedThroughput }} · ETA {{ formattedEta }}</span>
        </div>
        <div v-else class="text-lg font-bold text-ink tabular-nums">{{ formattedThroughput }}</div>
      </div>

      <div class="rounded-xl border border-line bg-surface fluid-card-pad">
        <div class="text-label-sm uppercase tracking-wider text-ink-2">Completed / Verified</div>
        <div class="flex items-baseline gap-2 mt-1">
          <span class="text-lg font-bold text-ok tabular-nums">{{ totalCompletedCount.toLocaleString() }}</span>
          <span v-if="totalCompletedCount + totalFailedCount > 0" class="text-label-sm text-ink-2 tabular-nums">{{ successRate }}% success</span>
        </div>
      </div>

      <div class="rounded-xl border border-line bg-surface fluid-card-pad">
        <div class="text-label-sm uppercase tracking-wider text-ink-2">Failed Transfers</div>
        <div class="flex items-baseline gap-2 mt-1">
          <button type="button" data-testid="kpi-failed" title="Show failed downloads" :class="['text-lg font-bold tabular-nums hover:underline', totalFailedCount > 0 ? 'text-error' : 'text-ink-2']" @click="viewFilter = 'failed'">{{ totalFailedCount.toLocaleString() }}</button>
          <span class="text-label-sm text-ink-2 tabular-nums">{{ queuedTotal.toLocaleString() }} queued</span>
        </div>
      </div>

      <div class="rounded-xl border border-line bg-surface fluid-card-pad flex items-center justify-between gap-2">
        <div>
          <div class="text-label-sm uppercase tracking-wider text-ink-2">Parallel Workers</div>
          <div class="text-lg font-bold text-accent-ink tabular-nums mt-1" data-testid="concurrency-value" aria-live="polite">{{ currentConcurrency }} parallel</div>
        </div>
        <div class="flex items-center gap-1" :title="`Parallel downloads (${DOWNLOAD_CONCURRENCY.min}-${DOWNLOAD_CONCURRENCY.max})`">
          <button
            type="button"
            data-testid="concurrency-less"
            aria-label="Fewer parallel downloads"
            class="h-8 w-8 rounded-lg bg-lowest border border-line-control text-sm font-semibold text-ink hover:bg-elevated hover:border-line-hover disabled:opacity-30 disabled:cursor-not-allowed transition-colors"
            :disabled="currentConcurrency <= DOWNLOAD_CONCURRENCY.min"
            @click="setConcurrency(currentConcurrency - 1)"
          >−</button>
          <button
            type="button"
            data-testid="concurrency-more"
            aria-label="More parallel downloads"
            class="h-8 w-8 rounded-lg bg-lowest border border-line-control text-sm font-semibold text-ink hover:bg-elevated hover:border-line-hover disabled:opacity-30 disabled:cursor-not-allowed transition-colors"
            :disabled="currentConcurrency >= DOWNLOAD_CONCURRENCY.max"
            @click="setConcurrency(currentConcurrency + 1)"
          >+</button>
        </div>
      </div>
    </section>


    <DownloadFailureGroups
      :groups="causeChips"
      :active-cause="causeFilter"
      :busy="isProcessing"
      @select="toggleCause"
      @retry="retryCause"
      @retry-all="retryFailed"
      @action="runGroupAction"
    />

    <div v-if="showQueueReport" class="flex shrink-0 flex-wrap gap-x-4 gap-y-1 border-t border-line bg-lowest/40 page-gutter py-2 text-label-sm text-ink-2" data-testid="queue-report">
      <span title="Total tracks included in the current download jobs">Selected <b>{{ queueStats?.job_selected ?? '—' }}</b></span>
      <span title="Tracks that can be queued for download">Eligible <b>{{ queueStats?.job_eligible ?? '—' }}</b></span>
      <span title="Excluded before queuing by the preflight filter">Excluded preflight <b>{{ (queueStats?.job_selected ?? 0) - (queueStats?.job_eligible ?? 0) }}</b></span>
      <span title="Tracks with no available download source on your connected services">Missing sources <b>{{ queueStats?.missing_sources ?? 0 }}</b></span>
      <span title="Tracks skipped because they are already queued or downloaded">Already queued or downloaded <b>{{ queueStats?.deduplicated ?? 0 }}</b></span>
      <span title="Downloads cancelled before completion">Cancelled <b>{{ queueStats?.cancelled ?? 0 }}</b></span>
      <span title="Completed audio files currently present on disk">Physical files <b>{{ queueStats?.physical_files ?? queueStats?.downloads_count ?? '—' }}</b></span>
      <span title="Percentage of finished downloads that succeeded">Success rate <b>{{ successRate }}%</b></span>
      <span data-testid="report-matched-sources" title="Queued tracks matched to a specific provider track ID">Matched sources <b>{{ auditReport?.source_locked_count ?? '—' }}</b></span>
      <span data-testid="report-unavailable-sources" title="Failed downloads whose provider track is no longer available or returned not found">Unavailable sources <b>{{ auditReport?.stale_source_count ?? '—' }}</b></span>
      <span title="Downloaded audio files found on disk">Audio <b>{{ auditReport?.audio_files ?? '—' }}</b></span>
      <span data-testid="report-synced-lyrics" title="Time-synced lyric sidecar files (.lrc) saved alongside tracks">Synced lyrics <b>{{ auditReport?.lrc_files ?? '—' }}</b></span>
      <span title="Cover artwork files saved alongside tracks">Covers <b>{{ auditReport?.cover_files ?? '—' }}</b></span>
      <span title="Digital booklet files saved alongside albums">Booklets <b>{{ auditReport?.booklet_files ?? '—' }}</b></span>
    </div>

    <DownloadJobPanel
      :jobs="downloadJobs"
      :progress="jobProgress"
      :account-labels="jobAccountLabels"
      :busy="jobActionBusy || jobsClearing || isProcessing"
      :clearing="jobsClearing"
      :paused="isPaused"
      :selected-job-id="jobFilter"
      :speeds="jobSpeeds"
      @cancel="handleCancelJob"
      @retry="handleRetryJob"
      @clear="handleClearFinishedJobs"
      @resume="resumeAll"
      @select="toggleJobFilter"
    />

    <div class="queue-split relative flex min-h-0 flex-1 border-t border-line">
      <div class="queue-list-column flex min-w-0 flex-1 flex-col">
        <div class="queue-grid h-8 shrink-0 border-b border-line bg-lowest/60 text-label-sm font-semibold uppercase tracking-wider text-ink-2" aria-hidden="true">
          <span class="col-status"><span class="col-status__label">Status</span></span><span class="col-track">Track</span><span class="col-album">Album</span><span class="col-service">Service</span><span class="col-requested">Requested</span><span class="col-delivered">Delivered</span><span class="col-progress">Progress / what to do</span>
        </div>
        <div
          class="sr-only"
          role="status"
          aria-live="polite"
          aria-atomic="true"
          data-testid="downloads-reorder-status"
        >
          {{ downloadsReorderStatus }}
        </div>

        <!-- Sin datos no se puede afirmar que la cola esté vacía. -->
        <div v-if="loadError" class="flex flex-col items-center justify-center text-center py-12 px-6" data-testid="downloads-load-error" role="alert">
          <span class="material-symbols-outlined text-[60px] text-error mb-4" aria-hidden="true">error</span>
          <SectionHeading class="text-xl font-bold text-ink mb-2">Could not load the download queue</SectionHeading>
          <p class="text-ink-2 mb-2 max-w-md">Your downloads are still there — the app could not read them just now.</p>
          <p class="select-text text-xs text-ink-2 mb-6 max-w-md break-words">{{ loadError }}</p>
          <button type="button" :class="primaryButton" @click="fetchData">
            <span class="material-symbols-outlined text-[18px]" aria-hidden="true">refresh</span>
            Retry
          </button>
        </div>

        <div ref="listRef" class="download-list relative min-h-0 flex-1 overflow-y-auto" data-testid="download-list" @scroll="onListScroll">
          <p v-if="searchCapped" class="page-gutter py-1 text-label-sm text-ink-2" data-testid="filter-capped-notice" role="status">
            Showing the newest {{ SEARCH_LIMIT.toLocaleString() }} matches. Narrow your search or filters to see more.
          </p>
          <DownloadsEmptyState
            v-if="!loadError && listItems.length === 0"
            :variant="emptyVariant"
            :title="emptyText"
            :description="emptyDescription"
            @clear-filters="clearAllFilters"
            @download-favorites="openFavorites(undefined)"
            @open-library="router.push('/library')"
          />
          <div class="relative" :style="{ height: totalHeight + 'px' }">
            <div class="absolute inset-x-0 top-0" role="list" aria-label="Downloads" :style="{ transform: `translateY(${offsetY}px)` }">
              <div
                v-for="row in visibleRows"
                :key="row.id"
                :class="['queue-grid queue-row cursor-pointer border-b border-line/50 text-xs focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent', ROW_CLASS[row.status], selectedId === row.id ? 'bg-elevated' : '']"
                :data-testid="row.status === 'downloading' ? `active-download-${row.id}` : `download-row-${row.id}`"
                :data-row-id="row.id"
                :style="{ height: rowHeight + 'px' }"
                :draggable="row.status === 'queued'"
                role="listitem"
                :aria-current="selectedId === row.id ? 'true' : undefined"
                :aria-label="rowAriaLabel(row)"
                :aria-keyshortcuts="row.status === 'queued' ? 'Enter ArrowUp ArrowDown Alt+ArrowUp Alt+ArrowDown Home End Delete R Escape' : 'Enter ArrowUp ArrowDown Home End Delete R Escape'"
                tabindex="0"
                @click="selectedId = row.id"
                @keydown="onRowKeydown($event, row)"
                @contextmenu.prevent="openRowMenu($event, row)"
                @dragstart="draggedId = row.id"
                @dragover.prevent
                @drop="onDrop(row)"
              >
                <span :class="['col-status flex items-center gap-2 font-semibold', row.missing ? 'text-warn' : STATUS_CLASS[row.status]]" :title="row.statusLabel">
                  <span class="material-symbols-outlined text-[16px]" aria-hidden="true">{{ row.missing ? 'warning' : STATUS_ICON[row.status] }}</span>
                  <span class="col-status__label">{{ row.statusLabel }}</span>
                </span>
                <span class="col-track truncate" :title="`${row.title} · ${row.artist}`"><b class="font-semibold text-ink">{{ row.title }}</b> <span class="text-ink-2">· {{ row.artist }}</span></span>
                <span class="col-album truncate text-ink-2" :title="row.album">{{ row.album }}</span>
                <span class="col-service flex min-w-0 items-center gap-2" :title="row.serviceLabel">
                  <span
                    v-if="row.serviceLabel !== 'Auto' && hasServiceLogo(row.serviceLabel)"
                    class="w-5 h-5 shrink-0 rounded-full flex items-center justify-center bg-elevated border border-line"
                    aria-hidden="true"
                  ><ServiceLogo :service="row.serviceLabel" size="xs" /></span>
                  <span
                    v-else-if="row.serviceLabel !== 'Auto'"
                    :class="['w-5 h-5 shrink-0 rounded-full flex items-center justify-center text-[10px] font-bold shadow-xs', getServiceSolidBadgeClass(row.serviceLabel)]"
                    aria-hidden="true"
                  >{{ getServiceInitial(row.serviceLabel) }}</span>
                  <span class="truncate">{{ row.serviceLabel }}</span>
                </span>
                <span class="col-requested truncate">{{ row.requestedLabel }}</span>
                <span class="col-delivered flex min-w-0 items-center" :title="row.deliveredLabel ?? ''">
                  <span
                    v-if="row.deliveredLabel"
                    :class="['truncate text-label-sm tracking-wide px-2 py-0.5 rounded-full border', row.belowRequest ? 'bg-warn/10 text-warn border-warn/30 font-medium' : getQualityStyle(row.deliveredLabel)]"
                    data-testid="delivered-badge"
                  >{{ row.deliveredLabel }}</span>
                  <span v-else class="text-ink-3 font-mono">—</span>
                </span>
                <span class="col-progress flex min-w-0 items-center gap-2">
                  <template v-if="row.status === 'downloading'">
                    <span
                      class="h-2 w-24 shrink-0 overflow-hidden rounded-full bg-highest"
                      role="progressbar"
                      :aria-label="`Download progress for ${row.title}`"
                      aria-valuemin="0"
                      aria-valuemax="100"
                      :aria-valuenow="row.percent !== null ? Math.round(row.percent) : undefined"
                    >
                      <span v-if="row.percent !== null" class="block h-full rounded-full bg-accent" :style="{ width: Math.min(100, Math.max(0, row.percent)) + '%' }"></span>
                      <span v-else class="indeterminate block h-full" data-testid="progress-indeterminate"></span>
                    </span>
                    <span class="w-10 shrink-0 text-right font-mono tabular-nums">{{ row.percent !== null ? `${Math.round(row.percent)}%` : '-- %' }}</span>
                  </template>
                  <span class="min-w-0 flex-1 truncate text-ink-2" :title="row.note">{{ row.note }}</span>
                  <button v-if="row.failure" type="button" :class="rowActionClass" data-testid="row-action" @click.stop="runAction(row.failure.actions[0], row)">
                    {{ actionLabel(row.failure.actions[0], row) }}
                  </button>
                  <button v-if="row.blocked === 'auth'" type="button" :class="rowActionClass" data-testid="row-reconnect" @click.stop="runAction('accounts', row)">
                    {{ actionLabel('accounts', row) }}
                  </button>
                  <button v-if="row.status === 'cancelled' && canRequeue(row.id)" type="button" :class="rowActionClass" data-testid="row-requeue" @click.stop="requeueCancelled(row.id)">
                    Queue again
                  </button>
                  <span v-if="row.status !== 'downloading'" class="row-hover flex shrink-0 items-center gap-1">
                    <ReorderControls
                      v-if="row.status === 'queued'"
                      :item-label="row.title"
                      :disable-prev="(queuedIndexById.get(row.id) ?? 0) === 0"
                      :disable-next="(queuedIndexById.get(row.id) ?? 0) >= queuedItemsRaw.length - 1"
                      :disabled="isReorderingQueue"
                      :reveal-on-hover="false"
                      @move-prev="moveQueuedRow(row, -1, 'prev')"
                      @move-next="moveQueuedRow(row, 1, 'next')"
                    />
                    <button v-if="row.status === 'complete'" type="button" class="icon-btn-target inline-flex h-8 w-8 items-center justify-center rounded-lg text-ink-2 hover:bg-elevated hover:text-accent" title="Phase Timings & Timeline" aria-label="Show details" @click.stop="selectedId = row.id">
                      <span class="material-symbols-outlined text-[18px]">info</span>
                    </button>
                    <button v-if="row.status === 'complete'" type="button" class="icon-btn-target inline-flex h-8 w-8 items-center justify-center rounded-lg text-ink-2 hover:bg-elevated hover:text-accent disabled:opacity-40" title="Show in Folder" aria-label="Show in folder" :disabled="!row.trackId || row.missing" @click.stop="showInFolder(row.trackId)">
                      <span class="material-symbols-outlined text-[18px]">folder_open</span>
                    </button>
                    <button type="button" class="icon-btn-target inline-flex h-8 w-8 items-center justify-center rounded-lg text-ink-2 hover:bg-elevated hover:text-error" title="Remove from queue" aria-label="Remove from queue" data-testid="row-remove" @click.stop="removeQueueItem(row.id)">
                      <span class="material-symbols-outlined text-[18px]">close</span>
                    </button>
                  </span>
                </span>
              </div>
            </div>
          </div>
        </div>

        <div v-if="historyFooter.length > 0" class="page-gutter flex shrink-0 border-t border-line">
          <button
            v-for="more in historyFooter"
            :key="more.status"
            type="button"
            :data-testid="`show-more-${more.status}`"
            class="flex-1 min-h-8 py-2 text-xs font-semibold text-accent hover:bg-elevated"
            @click="showMoreHistory(more.status)"
          >
            Show more {{ more.label }} ({{ more.remaining.toLocaleString() }} remaining)
          </button>
        </div>
      </div>

      <DownloadDetailPanel
        v-if="selected"
        :row="selected.row"
        :item="selected.item"
        :job-label="selected.jobLabel"
        @action="runAction($event, selected.row)"
        @remove="removeQueueItem(selected.row.id)"
        @cancel="cancelActiveItem(selected.row.id)"
        @requeue="requeueCancelled(selected.row.id)"
        @folder="showInFolder(selected.row.trackId)"
        @copy="copyReport"
        @close="selectedId = null"
      />
    </div>

    <BulkDownloadDialog
      v-model="bulkDownloadOpen"
      scope="favorites"
      :initial-quality="favoritesQuality"
      @advanced="showDownloadFavoritesModal = true"
      @started="handleBulkStarted"
    />
    <!-- Download Favorites Modal -->
    <DownloadFavoritesModal
      v-model="showDownloadFavoritesModal"
      :initial-quality="favoritesQuality"
      @enqueued="handleFavoritesEnqueued"
    />
    <ContextMenu
      :open="!!rowMenuAt"
      :x="rowMenuAt?.x ?? 0"
      :y="rowMenuAt?.y ?? 0"
      :items="downloadRowMenuItems"
      testid-prefix="downloads-context"
      @close="rowMenuAt = null"
    />
  </div>
</template>

<script setup lang="ts">
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'DownloadsView' })
import { ref, shallowRef, computed, watch, nextTick, onMounted, onUnmounted, onActivated, onDeactivated } from 'vue'
import { useRouter } from 'vue-router'
import { useToast } from '@/composables/useToast'
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm, confirmDestructive } from '@/composables/useToast'
import { queueApi, type QueueHistoryQuery } from '@/api/queue'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { useDownloadSettings, DOWNLOAD_CONCURRENCY } from '@/composables/useDownloadSettings'
import { openSearch } from '@/utils/searchEvents'
import { enqueueDownloads } from '@/api/downloadEnqueue'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { useDensity } from '@/composables/useDensity'
import {
  computeAdjacentIndex,
  moveItemInList,
  resolveReorderFocusTarget,
  useListReorder,
  type ReorderDirection,
} from '@/composables/useListReorder'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import type { Account, QueueStats, WorkerStatus, ProgressEvent } from '@/api/types'
import MissingDownloadsNotice from '@/components/MissingDownloadsNotice.vue'
import DownloadFavoritesModal from '@/components/DownloadFavoritesModal.vue'
import BulkDownloadDialog from '@/components/BulkDownloadDialog.vue'
import DownloadJobPanel from '@/components/DownloadJobPanel.vue'
import DownloadDetailPanel from '@/components/DownloadDetailPanel.vue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import StatusPill from '@/components/StatusPill.vue'
import DownloadFailureGroups from '@/components/DownloadFailureGroups.vue'
import DownloadsEmptyState from '@/components/DownloadsEmptyState.vue'
import PageHeader from '@/components/ui/PageHeader.vue'
import SectionHeading from '@/components/ui/SectionHeading.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import FilterBar, { type FilterOption } from '@/components/ui/FilterBar.vue'
import ReorderControls from '@/components/ui/ReorderControls.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { ICONS } from '@/design/icons'
import { getQualityStyle } from '@/utils/serviceBadges'
import { formatServiceName, getServiceInitial, getServiceSolidBadgeClass } from '@/utils/serviceMetadata'
import { hasServiceLogo } from '@/utils/serviceLogos'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import {
  compactPrimaryButton,
  compactSecondaryButton,
  primaryButton,
} from '@/utils/uiClasses'
import { auditDownloadQueue, libraryApi, reorderQueue, type QueueAuditReport } from '@/api/library'
import { useRouteQuery } from '@/composables/useRouteQuery'
import {
  cancelDownloadJob,
  clearDownloadJobs,
  getDownloadJobs,
  onDownloadJobProgress,
  retryDownloadJobFailed,
  type DownloadJob,
  type DownloadJobProgress,
} from '@/api/downloadJobs'
import { accountsApi } from '@/api/accounts'
import { causeOfClass, classesForCause, countByCause, UNCLASSIFIED_FAILURE, type FailureAction, type FailureCause } from '@/utils/downloadFailure'
import type { JobQuality } from '@/utils/downloadQuality'
import {
  actionLabel,
  buildDownloadReport,
  itemAlbum,
  itemArtist,
  itemService,
  itemTitle,
  rowStatus,
  scheduledRetryAt,
  toDownloadRow,
  type DownloadRow,
  type EnrichedQueueItem,
  type PhaseTimings,
  type RowContext,
  type RowStatus,
} from '@/utils/downloadRow'
import { copyText } from '@/utils/clipboard'

export interface ExtendedQueueStats extends QueueStats {
  initial_eligible_total?: number
}

export interface DownloadProgressPayload {
  queue_id?: number | string
  id?: number | string
  item_id?: number | string
  track_id?: number | string
  title?: string
  total_bytes?: number | null
  bytes_downloaded?: number | null
  prev_bytes?: number | null
  percent?: number | null
  progress_percent?: number | null
  percentage?: number | null
  instant_kbps?: number | null
  average_kbps?: number | null
  phase?: string | null
  status?: string | null
  message?: string | null
  error?: string | null
  terminal?: boolean
  phase_timings?: PhaseTimings | null
}

export type DownloadProgressEventPayload = DownloadProgressPayload & Partial<ProgressEvent>

const router = useRouter()
const entityActions = useEntityActions()
const rowMenuAt = ref<{ x: number; y: number; row: DownloadRow } | null>(null)
function openRowMenu(event: MouseEvent, row: DownloadRow) {
  selectedId.value = row.id
  rowMenuAt.value = { x: event.clientX, y: event.clientY, row }
}
const downloadRowMenuItems = computed<MenuItem[]>(() => {
  const row = rowMenuAt.value?.row
  if (!row) return []
  const leading: MenuItem[] = [
    { id: 'show-details', label: 'Show details', icon: 'info', run: () => { selectedId.value = row.id } },
  ]
  if (row.status === 'failed') {
    leading.push({ id: 'retry-download', label: 'Retry', icon: 'refresh', run: () => retryItem(row.id) })
  } else if (row.status === 'cancelled' && canRequeue(row.id)) {
    leading.push({ id: 'requeue-download', label: 'Queue again', icon: 'replay', run: () => requeueCancelled(row.id) })
  } else if (row.status === 'downloading') {
    leading.push({ id: 'cancel-download', label: 'Cancel download', icon: 'cancel', danger: true, run: () => cancelActiveItem(row.id) })
  }
  const trailing: MenuItem[] = [
    { id: 'remove-from-queue', label: 'Remove from queue', icon: 'close', danger: true, separatorBefore: true, run: () => removeQueueItem(row.id) },
  ]
  if (!row.trackId) return [...leading, ...trailing]
  const subject = {
    id: row.trackId,
    title: row.title,
    artist: row.artist,
    album: row.album,
    downloadStatus: row.status === 'complete' && !row.missing ? 'downloaded' : row.status,
  }
  const base = entityActions.trackHandlers(subject)
  return trackMenu(subject, {
    playNow: base.playNow,
    playNext: base.playNext,
    addToPlayQueue: base.addToPlayQueue,
    goToAlbum: base.goToAlbum,
    goToArtist: base.goToArtist,
    showMetadata: base.showMetadata,
    showInFolder: row.status === 'complete' && !row.missing ? () => showInFolder(row.trackId) : undefined,
    leading,
    trailing,
  })
})

// Constants for high performance rendering & IPC throttling
const { density } = useDensity()
const rowHeight = computed(() => DENSITY_ROW_HEIGHTS.download[density.value])
const OVERSCAN = 10   // extra rows above and below visible area
// Hasta el primer scroll no se mide: de sobra para una ventana alta (#770: la
// vista se queda en unos cientos de nodos).
const INITIAL_VIEWPORT = 1100
const PROGRESS_THROTTLE_MS = 250 // Max 4 IPC updates/sec per track
// #601: ventana del historial por estado. Leer la cola entera (hasta 50.000
// filas) costaba ~3 s de IPC por apertura y cada reactivación de KeepAlive
// repetía la lectura; los contadores reales vienen de get_queue_stats.
const HISTORY_PAGE = 250
/** D-31: cuántas coincidencias trae una búsqueda en el backend. */
const SEARCH_LIMIT = 2000
const SEARCH_DEBOUNCE_MS = 300
type HistoryStatus = 'complete' | 'failed' | 'cancelled'
type PagedStatus = 'queued' | HistoryStatus

const ROW_CLASS: Record<RowStatus, string> = {
  downloading: 'download-item',
  queued: 'queue-item',
  failed: 'failed-item',
  complete: 'completed-item',
  skipped: 'skipped-item',
  cancelled: 'cancelled-item',
}

const STATUS_CLASS: Record<RowStatus, string> = {
  downloading: 'text-accent',
  queued: 'text-ink-2',
  failed: 'text-error',
  complete: 'text-ok',
  skipped: 'text-warn',
  cancelled: 'text-ink-2',
}

const STATUS_ICON: Record<RowStatus, string> = {
  downloading: 'progress_activity',
  queued: 'schedule',
  failed: 'error',
  complete: 'check_circle',
  skipped: 'skip_next',
  cancelled: 'block',
}

/** El botón de acción de una fila fallida: pequeño, de la familia secundaria. */
const rowActionClass = 'shrink-0 min-h-8 rounded-lg border border-line bg-surface px-2.5 py-1 text-xs font-semibold text-ink-2 hover:bg-elevated'

// Event bus for real-time updates
const { on } = useEventBus()
const toast = useToast()

const favoritesQuality = ref<JobQuality | undefined>(undefined)

const bulkDownloadOpen = ref(false)
function openFavorites(quality: JobQuality | undefined) {
  favoritesQuality.value = quality
  bulkDownloadOpen.value = true
}

async function handleBulkStarted(jobIds: number[]) {
  if (jobIds.length > 0) await Promise.all([fetchData(), loadJobs()])
}

const showDownloadFavoritesModal = ref(false)
const auditReport = ref<QueueAuditReport | null>(null)

// D08 (#120): jobs panel state. The job list is the persisted view; the event
// keeps counters and progress live between refetches.
const downloadJobs = ref<DownloadJob[]>([])
const jobProgress = ref<Record<number, DownloadJobProgress>>({})
const jobActionBusy = ref(false)
const jobsClearing = ref(false)
const accountsById = ref<Record<number, Account>>({})

const jobAccountLabels = computed<Record<number, string>>(() => {
  const labels: Record<number, string> = {}
  for (const account of Object.values(accountsById.value)) {
    labels[account.id] = accountDisplayName(account)
  }
  return labels
})

function accountDisplayName(account: Account): string {
  const identity = account.display_name || account.email || `Account #${account.id}`
  return `${identity} (${formatServiceName(account.service_name)})`
}

function accountLabelForItem(item: EnrichedQueueItem): string {
  if (item.resolved_account_name) return item.resolved_account_name
  const accountId = item.resolved_account_id
  if (accountId != null) {
    const account = accountsById.value[accountId]
    if (account) return accountDisplayName(account)
    return `Account #${accountId}`
  }
  return 'Automatic'
}

async function loadJobs() {
  try {
    const jobs = await getDownloadJobs(50)
    downloadJobs.value = Array.isArray(jobs) ? jobs : []
  } catch (e) {
    console.error('Failed to load download jobs:', e)
  }
}

async function loadJobAccounts() {
  try {
    const accounts = await accountsApi.getAccounts()
    const byId: Record<number, Account> = {}
    for (const account of accounts) {
      byId[account.id] = account
    }
    accountsById.value = byId
  } catch (e) {
    // The account label is informative; the job still works with the account
    // resolved by the backend.
    console.warn('Failed to load accounts for download jobs:', e)
  }
}

function isTerminalJob(job: DownloadJob): boolean {
  return job.status !== 'running'
}

function replaceJob(updated: DownloadJob) {
  const index = downloadJobs.value.findIndex((job) => job.id === updated.id)
  if (index === -1) {
    downloadJobs.value = [updated, ...downloadJobs.value]
    return
  }
  const next = [...downloadJobs.value]
  next[index] = updated
  downloadJobs.value = next
}

/** Drop the live projection so the persisted command result drives the row. */
function resetJobProgress(jobId: number) {
  if (jobProgress.value[jobId] === undefined) return
  const next = { ...jobProgress.value }
  delete next[jobId]
  jobProgress.value = next
}

function handleDownloadJobProgress(payload: DownloadJobProgress | null | undefined) {
  if (!payload || typeof payload.job_id !== 'number') return
  if (!viewActive) {
    hiddenJobProgress.set(payload.job_id, payload)
    return
  }

  jobProgress.value = { ...jobProgress.value, [payload.job_id]: payload }

  const index = downloadJobs.value.findIndex((job) => job.id === payload.job_id)
  if (index === -1) {
    // A job created by another view may have started after the last fetch:
    // its rows are missing too, not only the job.
    requestRefresh('new')
    return
  }

  const current = downloadJobs.value[index]
  const next = [...downloadJobs.value]
  next[index] = {
    ...current,
    label: payload.label ?? current.label,
    status: payload.status,
    requestedCount: payload.total || current.requestedCount,
    completedCount: payload.completed,
    failedCount: payload.failed,
    skippedCount: payload.skipped,
  }
  downloadJobs.value = next

  // The terminal event carries the final counters and timestamp; refetch once
  // so the persisted job replaces the live projection.
  // Las filas del job ya llegaron por sus eventos de pista; faltan las nuevas
  // (si las hubo), los contadores persistidos y el propio job.
  if (payload.terminal) requestRefresh('new')
}

async function handleCancelJob(jobId: number) {
  if (jobActionBusy.value) return
  // D-10: confirmar con lo que queda por bajar antes de cancelar la cola del trabajo.
  const job = downloadJobs.value.find(j => j.id === jobId)
  const pending = job ? Math.max(0, job.requestedCount - job.completedCount - job.failedCount - job.skippedCount) : 0
  const confirmed = await confirm(
    pending > 0
      ? `Cancel the ${pending.toLocaleString()} tracks of this job that have not downloaded yet? The track downloading now will finish.`
      : 'Cancel the tracks of this job that have not downloaded yet? The track downloading now will finish.',
    { title: 'Cancel pending downloads', variant: 'warning', confirmLabel: 'Cancel pending' }
  )
  if (confirmed !== true) return
  jobActionBusy.value = true
  try {
    const job = await cancelDownloadJob(jobId)
    resetJobProgress(jobId)
    replaceJob(job)
    toast.info('Job cancellation requested', 'Queued tracks were cancelled; the active download will finish.')
  } catch (e) {
    toast.error('Could not cancel the job', String(e))
  } finally {
    jobActionBusy.value = false
  }
}

async function handleRetryJob(jobId: number) {
  if (jobActionBusy.value) return
  jobActionBusy.value = true
  try {
    const job = await retryDownloadJobFailed(jobId)
    resetJobProgress(jobId)
    replaceJob(job)
    toast.success('Retrying failed tracks', `Only the failed tracks of job #${jobId} were requeued.`)
    // #609-A4: el reintento reencola filas conservando su id; si quedaron por
    // debajo del watermark de la última lectura, hay que releer el conjunto de
    // trabajo (activos + en cola) y no solo ids mayores.
    void fetchNewRows(true)
  } catch (e) {
    toast.error('Could not retry the job', String(e))
  } finally {
    jobActionBusy.value = false
  }
}

async function handleClearFinishedJobs() {
  if (jobsClearing.value) return
  const finished = downloadJobs.value.filter(isTerminalJob)
  if (finished.length === 0) return

  const confirmed = await confirmDestructive(
    `Clear ${finished.length.toLocaleString()} finished job${finished.length === 1 ? '' : 's'}? The downloads ledger is kept.`,
    { title: 'Clear Finished Jobs', confirmLabel: 'Clear finished jobs' },
  )
  if (confirmed !== true) return

  jobsClearing.value = true
  try {
    const removed = await clearDownloadJobs()
    const finishedIds = new Set(finished.map((job) => job.id))
    downloadJobs.value = downloadJobs.value.filter((job) => !finishedIds.has(job.id))
    const remainingProgress = { ...jobProgress.value }
    for (const id of finishedIds) delete remainingProgress[id]
    jobProgress.value = remainingProgress
    if (removed === 0) toast.info('No finished jobs to clear')
    else toast.success('Finished jobs cleared', `${removed} job${removed === 1 ? '' : 's'} removed; the downloads ledger is untouched.`)
  } catch (e) {
    toast.error('Could not clear finished jobs', String(e))
  } finally {
    jobsClearing.value = false
  }
}

async function handleFavoritesEnqueued(res: { message: string }) {
  toast.success('Download job created', res.message)
  await Promise.all([fetchData(), loadJobs()])
}

// Toolbar state
type ViewFilter = 'all' | 'active' | 'queued' | 'completed' | 'failed' | 'cancelled'
const viewFilter = ref<ViewFilter>('all')
const searchQuery = ref('')
const jobFilter = ref<number | null>(null)
const serviceFilter = ref('')
const causeFilter = ref<FailureCause | null>(null)
const selectedId = ref<number | null>(null)
const loading = ref(true)
/** Last queue load failure; distinguishes "empty" from "could not be read". */
const loadError = ref<string | null>(null)
const isProcessing = ref(false)
/** #617: feedback for the explicit missing-file cleanup. */
const missingRowsNotice = ref('')

const showQueueReport = ref(false)
const showSecondaryMenu = ref(false)
/** El historial cargado agotó lo que el backend tiene de ese estado. */
const queuedExhausted = ref(false)
const completedExhausted = ref(false)
const failedExhausted = ref(false)
const cancelledExhausted = ref(false)
/** X-57: una consulta filtrada del historial aún en vuelo. */
const searching = ref(false)
const searchCapped = ref(false)
/**
 * D-02: cursor del historial por estado — el id MÍNIMO de la última página
 * realmente cargada (las páginas van de la más nueva a la más vieja), no de lo
 * que la vista tiene: una fila suelta llegada por evento o por búsqueda no debe
 * moverlo (#609-A2).
 */
const historyCursor: Partial<Record<HistoryStatus, number>> = {}
/** Cursor `afterId` para paginar `queued` bajo demanda en orden ascendente por id. */
let queuedCursor: number | undefined
/**
 * #609-A3: generación del historial. Se incrementa cuando el historial se
 * limpia o se reemplaza; una respuesta de «Show More» en vuelo que capturó una
 * generación anterior se descarta al volver.
 */
let historyGeneration = 0
function bumpHistoryGeneration() {
  historyGeneration += 1
}

// Backend data
const queueStats = ref<ExtendedQueueStats>({ total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 })
const workerStatus = ref<WorkerStatus>({ running: true, paused: false, active_downloads: 0, max_concurrent: 3 })
// R11: the queue can arrive with up to 50,000 rows. Storing them in a plain `ref`
// turned them into 50,000 reactive proxies that Vue walked on every progress
// event: measured at 194 ms of main thread per event (ui/scripts/
// measure-downloads-reactivity.mts), versus 2.7 ms with plain data. Here the
// items are plain objects; structural membership/status changes bump
// `structureTick`, while 250 ms numeric progress flushes bump `progressTick`.
const rawQueueItems = shallowRef<EnrichedQueueItem[]>([])
const queueItemsById = new Map<number, EnrichedQueueItem>()
let maxKnownQueueId = 0
const structureTick = ref(0)
const progressTick = ref(0)

function setRawQueueItems(items: EnrichedQueueItem[]) {
  rawQueueItems.value = items
  queueItemsById.clear()
  let maxId = 0
  for (const item of items) {
    queueItemsById.set(item.id, item)
    if (item.id > maxId) maxId = item.id
  }
  maxKnownQueueId = maxId
  structureTick.value += 1
}

/** The current queue; reading it registers the `structureTick` dependency. */
function currentQueueItems(): EnrichedQueueItem[] {
  void structureTick.value
  return rawQueueItems.value
}

// Concurrency state (1 to 10 threads — S203, reactive & persisted in AppState)
const currentConcurrency = computed(() => {
  return workerStatus.value?.max_concurrent ?? 3
})

async function setConcurrency(threads: number) {
  const clamped = Math.max(DOWNLOAD_CONCURRENCY.min, Math.min(DOWNLOAD_CONCURRENCY.max, threads))
  // D-25: se pinta antes de esperar, para que dos clics seguidos sumen dos.
  const previous = workerStatus.value.max_concurrent
  workerStatus.value.max_concurrent = clamped
  try {
    await queueApi.setMaxConcurrent(clamped)
    settings.concurrentDownloads = String(clamped)
    toast.success('Concurrency Updated', `Worker set to ${clamped} concurrent thread${clamped > 1 ? 's' : ''}`)
  } catch (err) {
    workerStatus.value.max_concurrent = previous
    toast.error('Failed to update concurrent worker threads', String(err))
  }
}

// Worker paused state
const isPaused = computed(() => workerStatus.value?.paused ?? workerStatus.value?.is_paused ?? false)

// Timestamp map for progress event throttling
const lastProgressTimestamps = new Map<number | string, number>()

// #753: los avisos llegan hasta 4 veces por segundo y por descarga, y cada
// cambio reactivo repinta la vista entera (también oculta en KeepAlive, mientras
// se mira otra pantalla). Los datos se aplican según llegan; el aviso a Vue es
// uno por ventana, y ninguno con la vista oculta.
const UI_FLUSH_MS = 250
let lastFlushAt = 0
let flushTimer: ReturnType<typeof setTimeout> | null = null
let throughputSample = 0
let pendingStructureFlush = false
const hiddenJobProgress = new Map<number, DownloadJobProgress>()

function flushProgress() {
  cancelProgressFlush()
  lastFlushAt = Date.now()
  if (pendingStructureFlush) {
    pendingStructureFlush = false
    structureTick.value += 1
  }
  if (activeDownloads.value.length === 0) throughputSample = 0
  throughputKbps.value = throughputSample
  progressTick.value += 1
}

function scheduleProgressFlush(immediate: boolean) {
  if (!viewActive) return
  const wait = Math.min(UI_FLUSH_MS, lastFlushAt + UI_FLUSH_MS - Date.now())
  if (immediate || wait <= 0) flushProgress()
  else flushTimer ??= setTimeout(flushProgress, wait)
}

function cancelProgressFlush() {
  if (flushTimer) {
    clearTimeout(flushTimer)
    flushTimer = null
  }
}

// ==============================================
// FILTROS Y LISTA
// ==============================================
function itemsWithStatus(status: RowStatus) {
  return computed(() => currentQueueItems().filter(item => rowStatus(item) === status))
}

const activeDownloads = itemsWithStatus('downloading')
const queuedItemsRaw = itemsWithStatus('queued')
const completedItemsRaw = itemsWithStatus('complete')
const failedItemsRaw = itemsWithStatus('failed')
const cancelledItemsRaw = computed(() =>
  currentQueueItems().filter(item => {
    const status = rowStatus(item)
    return status === 'cancelled' || status === 'skipped'
  }),
)
const retryScheduledCount = computed(() => queueStats.value?.retry_scheduled ?? 0)
/**
 * Píldora y pestaña comparten número (D-17). Con la cola en ventana, el
 * recuento real llega de get_queue_stats y max() cubre el desfase en vuelo.
 */
const totalQueuedCount = computed(() =>
  Math.max((queueStats.value?.queued ?? 0) + retryScheduledCount.value, queuedItemsRaw.value.length)
)
const queuedCount = totalQueuedCount

// #601: con el historial en ventana, los contadores visibles son los reales
// (get_queue_stats); lo cargado solo puede superarlos durante los ~400 ms que
// tarda el refresco tras un evento de progreso, y max() cubre ese hueco.
const totalCompletedCount = computed(() =>
  Math.max(queueStats.value?.completed ?? 0, completedItemsRaw.value.length)
)
const totalFailedCount = computed(() =>
  Math.max((queueStats.value?.failed ?? 0) - retryScheduledCount.value, failedItemsRaw.value.length)
)
/** Lo que «Clear failed» borra: también las que esperan un reintento (D-03). */
const allFailedCount = computed(() =>
  Math.max(queueStats.value?.failed ?? 0, totalFailedCount.value)
)
const totalCancelledCount = computed(() =>
  Math.max(queueStats.value?.cancelled ?? 0, cancelledItemsRaw.value.length)
)
const totalItemCount = computed(() => currentQueueItems().length)
const statsTotalCount = computed(() => queueStats.value?.total ?? totalItemCount.value)
const activeCount = computed(() =>
  Math.max(queueStats.value?.active ?? queueStats.value?.downloading ?? 0, activeDownloads.value.length)
)
const queuedTotal = queuedCount

// Same order, names and icons as the 06 · Downloads filter card.
const filterTabs = computed<FilterOption[]>(() => [
  { value: 'all', label: 'All Queue', icon: ICONS.system.batches, count: statsTotalCount.value, testid: 'tab-all' },
  { value: 'active', label: 'Active', icon: ICONS.sync.downloading, count: activeCount.value, testid: 'tab-active' },
  { value: 'queued', label: 'Queued', icon: ICONS.status.scheduled, count: queuedCount.value, testid: 'tab-queued' },
  { value: 'completed', label: 'Completed', icon: ICONS.status.success, count: totalCompletedCount.value, testid: 'tab-completed' },
  { value: 'failed', label: 'Failed', icon: ICONS.status.warningOutline, count: totalFailedCount.value, testid: 'tab-failed' },
  { value: 'cancelled', label: 'Cancelled', icon: ICONS.status.blocked, count: totalCancelledCount.value, testid: 'tab-cancelled' },
])

const serviceOptions = computed(() => {
  const services = new Set(currentQueueItems().map(item => itemService(item).toLowerCase()).filter(Boolean))
  if (serviceFilter.value) services.add(serviceFilter.value)
  return [...services].sort()
})

function matchesFilters(item: EnrichedQueueItem): boolean {
  if (jobFilter.value !== null && item.job_id !== jobFilter.value) return false
  if (serviceFilter.value && itemService(item).toLowerCase() !== serviceFilter.value) return false
  const query = searchQuery.value.toLowerCase().trim()
  if (!query) return true
  return [itemTitle(item), itemArtist(item), itemAlbum(item), itemService(item), item.error_message || '']
    .some(text => text.toLowerCase().includes(query))
}

/** La lista única: activas, fallos, cola, hechas y, al final, las omitidas. */
const listItems = computed(() => {
  const groups: Record<RowStatus, EnrichedQueueItem[]> = {
    downloading: [], failed: [], queued: [], complete: [], skipped: [], cancelled: [],
  }
  for (const item of currentQueueItems()) {
    const status = rowStatus(item)
    if (status && matchesFilters(item)) groups[status].push(item)
  }
  if (causeFilter.value) {
    return groups.failed.filter(item => causeOfClass(item.failure_class) === causeFilter.value)
  }
  switch (viewFilter.value) {
    case 'active': return groups.downloading
    case 'queued': return groups.queued
    case 'failed': return groups.failed
    case 'completed': return groups.complete
    case 'cancelled': return [...groups.cancelled, ...groups.skipped]
    default:
      // Historial plegado: solo lo que pide atención (activas, fallos, cola).
      if (historyCollapsed.value) return [...groups.downloading, ...groups.failed, ...groups.queued]
      return Object.values(groups).flat()
  }
})

// Historial plegable: «All» puede traer miles de filas terminadas que tapan lo
// que necesita atención. Se recuerda entre visitas; sin almacenamiento, vale
// la sesión.
const HISTORY_COLLAPSED_KEY = 'syncify.downloads.historyCollapsed'
function readHistoryCollapsed(): boolean {
  try {
    return localStorage.getItem(HISTORY_COLLAPSED_KEY) === '1'
  } catch {
    return false
  }
}
const historyCollapsed = ref(readHistoryCollapsed())
function toggleHistory() {
  historyCollapsed.value = !historyCollapsed.value
  try {
    localStorage.setItem(HISTORY_COLLAPSED_KEY, historyCollapsed.value ? '1' : '0')
  } catch {
    // Solo es una comodidad: sin almacenamiento no se recuerda.
  }
  resetScroll()
}
/** Lo que plegar oculta: lo terminado y lo omitido o cancelado. */
const historyCount = computed(() => totalCompletedCount.value + totalCancelledCount.value)

const hasActiveFilters = computed(() =>
  Boolean(searchQuery.value.trim()) || jobFilter.value !== null || Boolean(serviceFilter.value) || causeFilter.value !== null,
)

function clearAllFilters() {
  searchQuery.value = ''
  jobFilter.value = null
  serviceFilter.value = ''
  causeFilter.value = null
}

const isReading = computed(() => loading.value || searching.value)

type EmptyVariant = 'loading' | 'filtered' | 'empty' | 'tab'
const emptyVariant = computed<EmptyVariant>(() => {
  if (isReading.value) return 'loading'
  if (hasActiveFilters.value) return 'filtered'
  return viewFilter.value === 'all' ? 'empty' : 'tab'
})

const emptyDescription = computed(() => {
  switch (emptyVariant.value) {
    case 'loading': return ''
    case 'filtered': return 'Try adjusting your search or filters.'
    case 'empty': return 'Download your favorites or pick tracks in the Library and they will show up here with their progress.'
    default:
      return {
        all: '',
        active: 'Nothing is downloading right now. Queued tracks start as soon as a slot is free.',
        queued: 'Tracks you queue wait here until a slot is free.',
        failed: 'Nothing failed. Problems would be grouped by reason here.',
        completed: 'Finished downloads appear here.',
        cancelled: 'Downloads you cancel, and tracks no service offers, appear here.',
      }[viewFilter.value]
  }
})

const emptyText = computed(() => {
  if (isReading.value) return searching.value ? 'Searching…' : 'Loading the queue…'
  if (searchQuery.value.trim() || jobFilter.value !== null || serviceFilter.value || causeFilter.value) {
    return 'No tracks match these filters'
  }
  return {
    all: 'No downloads yet',
    active: 'No active downloads running',
    queued: 'No tracks queued',
    failed: 'No failed downloads',
    completed: 'No completed downloads yet',
    cancelled: 'No cancelled downloads',
  }[viewFilter.value]
})

/** Chips «Problems»: el recuento es de toda la cola; sin él, de lo cargado. */
const causeChips = computed(() => {
  const fromStats = queueStats.value?.failure_classes
  if (fromStats && Object.keys(fromStats).length > 0) return countByCause(fromStats)
  const counts: Record<string, number> = {}
  for (const item of failedItemsRaw.value) {
    const name = item.failure_class || UNCLASSIFIED_FAILURE
    counts[name] = (counts[name] ?? 0) + 1
  }
  return countByCause(counts)
})

function toggleCause(cause: FailureCause) {
  causeFilter.value = causeFilter.value === cause ? null : cause
  if (causeFilter.value) viewFilter.value = 'failed'
}

function toggleJobFilter(jobId: number) {
  jobFilter.value = jobFilter.value === jobId ? null : jobId
}

watch(viewFilter, (view) => {
  if (view !== 'failed') causeFilter.value = null
})

/** «Show more» de la cola o el historial que la vista actual tiene a medias. */
const historyFooter = computed(() => {
  if (hasActiveFilters.value) return []
  const sections = [
    { status: 'queued' as const, label: 'queued', views: ['all', 'queued'], total: totalQueuedCount.value, loaded: queuedItemsRaw.value.length, exhausted: queuedExhausted.value },
    { status: 'failed' as const, label: 'failed', views: ['all', 'failed'], total: totalFailedCount.value, loaded: failedItemsRaw.value.length, exhausted: failedExhausted.value },
    { status: 'complete' as const, label: 'done', views: ['all', 'completed'], total: totalCompletedCount.value, loaded: completedItemsRaw.value.length, exhausted: completedExhausted.value },
    { status: 'cancelled' as const, label: 'cancelled', views: ['all', 'cancelled'], total: totalCancelledCount.value, loaded: cancelledItemsRaw.value.length, exhausted: cancelledExhausted.value },
  ]
  return sections
    .filter(s => !(historyCollapsed.value && viewFilter.value === 'all' && s.status !== 'failed' && s.status !== 'queued'))
    .filter(s => s.views.includes(viewFilter.value) && !s.exhausted && s.total > s.loaded)
    .map(s => ({ status: s.status, label: s.label, remaining: s.total - s.loaded }))
})

// ==============================================
// LIVE TELEMETRY & ARTIFACT METRICS
// ==============================================
const throughputKbps = ref<number>(0)
const progressSamples: { time: number; bytes: number }[] = []
const prevItemProgress = new Map<number | string, number>()

const successRate = computed<number>(() => {
  if (queueStats.value && typeof queueStats.value.success_rate === 'number') {
    return Math.round(queueStats.value.success_rate * 10) / 10
  }
  const finished = totalCompletedCount.value + totalFailedCount.value
  if (finished === 0) return 100.0
  return Math.round((totalCompletedCount.value / finished) * 1000) / 10
})

const formattedThroughput = computed<string>(() => {
  const kbps = throughputKbps.value
  if (kbps <= 0 || activeDownloads.value.length === 0) return '0 KB/s'
  if (kbps >= 1024) {
    return `${(kbps / 1024).toFixed(1)} MB/s`
  }
  return `${Math.round(kbps)} KB/s`
})

const etaSeconds = computed<number | null>(() => {
  void progressTick.value
  const activeCount = activeDownloads.value.length
  // D-04: lo bloqueado no avanza y no entra en la estimación.
  const loadedBlocked = queuedItemsRaw.value.filter(item => item.blocked_reason).length
  const pendingCount = Math.max(0, totalQueuedCount.value - loadedBlocked)
  if (activeCount === 0 && pendingCount === 0) return 0
  if (isPaused.value) return null

  // D-06: sin velocidad real no hay estimación (antes suponía 1.5 MB/s). El
  // tamaño por pista sale de las filas activas que lo conocen; 25 MB solo si
  // ninguna lo sabe todavía.
  const currentSpeedBytesPerSec = throughputKbps.value * 1024
  if (currentSpeedBytesPerSec <= 0) return null
  const knownSizes = activeDownloads.value.map(item => item.total_bytes ?? 0).filter(bytes => bytes > 0)
  const avgTrackBytes = knownSizes.length > 0
    ? knownSizes.reduce((sum, bytes) => sum + bytes, 0) / knownSizes.length
    : 25 * 1024 * 1024
  const activeRemainingBytes = activeDownloads.value.reduce((acc, item) => {
    if (item.total_bytes && item.total_bytes > 0) return acc + Math.max(0, item.total_bytes - (item.bytes_downloaded ?? 0))
    return acc + ((100 - (item.progress_percent || 0)) / 100) * avgTrackBytes
  }, 0)
  const totalRemainingBytes = (pendingCount * avgTrackBytes) + activeRemainingBytes

  const est = Math.ceil(totalRemainingBytes / currentSpeedBytesPerSec)
  return Math.max(1, est)
})

const formattedEta = computed<string>(() => {
  const s = etaSeconds.value
  if (s === 0) return 'Completed'
  if (s === null) return isPaused.value ? 'Paused' : '—'
  if (s < 60) return `${s}s`
  const mins = Math.floor(s / 60)
  const secs = s % 60
  if (mins < 60) {
    return secs > 0 ? `${mins}m ${secs}s` : `${mins}m`
  }
  const hours = Math.floor(mins / 60)
  const remMins = mins % 60
  return `${hours}h ${remMins}m`
})

// ==============================================
// FILAS (ventana virtual, ADR-0025)
// ==============================================
const {
  containerRef: listRef,
  totalHeight,
  offsetY,
  visibleItems,
  handleScroll: onListScroll,
  reset: resetScroll,
  scrollToOffset,
} = useVirtualWindow(listItems, {
  rowHeight,
  overscan: OVERSCAN,
  initialViewportHeight: INITIAL_VIEWPORT,
  emptyViewportHeight: INITIAL_VIEWPORT,
})

watch([viewFilter, searchQuery, jobFilter, serviceFilter, causeFilter], () => resetScroll())

function rowContext(): RowContext {
  return { accountLabel: accountLabelForItem, throughputKbps: throughputKbps.value, paused: isPaused.value }
}

// R11: solo se mapea lo que se pinta.
const visibleRows = computed(() => {
  void progressTick.value
  const context = rowContext()
  return visibleItems.value.map(item => toDownloadRow(item, rowStatus(item)!, context))
})

/** KB/s que suman las pistas activas de cada trabajo (de sus avisos de progreso). */
const jobSpeeds = computed<Record<number, number>>(() => {
  void progressTick.value
  const speeds: Record<number, number> = {}
  for (const item of activeDownloads.value) {
    if (item.job_id == null) continue
    speeds[item.job_id] = (speeds[item.job_id] ?? 0) + (item.instant_kbps ?? 0)
  }
  return speeds
})

function jobName(jobId: number | null | undefined): string {
  if (jobId == null) return '—'
  const job = downloadJobs.value.find(candidate => candidate.id === jobId)
  return job ? `${job.label || job.kind} #${jobId}` : `#${jobId}`
}

/** La fila abierta en el panel. Copia: el original se muta en el sitio. */
const selected = computed(() => {
  void structureTick.value
  void progressTick.value
  if (selectedId.value === null) return null
  const item = queueItemsById.get(selectedId.value)
  const status = item && rowStatus(item)
  if (!item || !status) return null
  const copy: EnrichedQueueItem = { ...item, timeline: item.timeline?.slice() }
  return { item: copy, row: toDownloadRow(copy, status, rowContext()), jobLabel: jobName(item.job_id) }
})

function openSettings(tab: 'general' | 'sync' | 'quality' | 'folders') {
  void router.push({ path: '/settings', query: { tab } })
}

function openAccounts(serviceId: string) {
  void router.push(serviceId ? { path: '/accounts', query: { service: serviceId } } : '/accounts')
}

/** D-27: cada acción aterriza donde se resuelve. */
function runAction(action: FailureAction, row: DownloadRow) {
  switch (action) {
    case 'retry':
      void retryItem(row.id)
      break
    case 'accounts':
      openAccounts(row.serviceId)
      break
    case 'search':
      openSearch({ query: `${row.title} ${row.artist}`, tab: 'providers' })
      break
    case 'settings':
      openSettings(row.failure?.cause === 'quality' ? 'quality' : 'general')
      break
    case 'review': {
      const item = queueItemsById.get(row.id)
      openReviews(item?.failure_class === 'needs_review')
      break
    }
  }
}

function openReviews(downloads: boolean) {
  void router.push({ path: '/reviews', query: { tab: downloads ? 'download' : 'identity' } })
}

/** Acciones de un grupo de fallos (no necesitan una fila concreta). */
function runGroupAction(action: FailureAction, cause: FailureCause) {
  const group = failedItemsRaw.value.filter(item => causeOfClass(item.failure_class) === cause)
  const first = group[0]
  switch (action) {
    case 'accounts':
      openAccounts(first ? itemService(first).toLowerCase() : '')
      break
    case 'settings':
      openSettings(cause === 'quality' ? 'quality' : 'general')
      break
    case 'review':
      openReviews(group.some(item => item.failure_class === 'needs_review'))
      break
    case 'search':
      openSearch({ query: first ? `${itemTitle(first)} ${itemArtist(first)}` : '', tab: 'providers' })
      break
    case 'retry':
      break
  }
}

const requeueInFlight = new Set<number>()

/** Pistas con una fila viva: su cancelada anterior ya no se ofrece encolar. */
const liveTrackIds = computed(() => new Set([
  ...activeDownloads.value.map(item => item.track_id),
  ...queuedItemsRaw.value.map(item => item.track_id),
]))

function canRequeue(id: number): boolean {
  const item = queueItemsById.get(id)
  return !!item && !liveTrackIds.value.has(item.track_id)
}

/** D-09: una cancelada se vuelve a encolar como fila nueva; la vieja queda de historial. */
async function requeueCancelled(id: number) {
  if (requeueInFlight.has(id)) return
  requeueInFlight.add(id)
  try {
    await enqueueDownloads({ target: 'requeue', queueId: id })
    toast.success('Queued again')
    await fetchData()
  } catch (e) {
    if (/Already(Queued|Downloaded):/.test(String(e))) {
      toast.info('Not queued', String(e).replace(/^.*Already(Queued|Downloaded): /, ''))
    } else {
      toast.error('Could not queue this track again', String(e))
    }
  } finally {
    requeueInFlight.delete(id)
  }
}

// Teclado: las flechas mueven el foco entre filas (también las que la ventana
// virtual aún no pintó), Enter/Espacio abre el detalle, R reintenta una
// fallida, Supr la quita y Esc cierra el detalle.
function rowAriaLabel(row: DownloadRow): string {
  const progress = row.percent !== null ? ` ${Math.round(row.percent)}%` : ''
  const note = row.note ? `. ${row.note}` : ''
  return `${row.statusLabel}${progress}: ${row.title} by ${row.artist}${note}`
}

function focusRowAt(index: number) {
  const items = listItems.value
  if (items.length === 0) return
  const clamped = Math.max(0, Math.min(items.length - 1, index))
  const id = items[clamped].id
  const container = listRef.value
  if (container) {
    const top = clamped * rowHeight.value
    const view = container.clientHeight || INITIAL_VIEWPORT
    if (top < container.scrollTop) scrollToOffset(top)
    else if (top + rowHeight.value > container.scrollTop + view) scrollToOffset(top + rowHeight.value - view)
  }
  void nextTick(() => {
    container?.querySelector<HTMLElement>(`[data-row-id="${id}"]`)?.focus()
  })
}

function onRowKeydown(event: KeyboardEvent, row: DownloadRow) {
  if (
    row.status === 'queued' &&
    event.altKey &&
    !event.ctrlKey &&
    !event.metaKey &&
    (event.key === 'ArrowUp' || event.key === 'ArrowDown')
  ) {
    event.preventDefault()
    const delta: -1 | 1 = event.key === 'ArrowUp' ? -1 : 1
    const fromButton = (event.target as HTMLElement | null)?.closest('button[data-reorder-control]')
    const focusMode: 'row' | ReorderDirection = fromButton
      ? (delta < 0 ? 'prev' : 'next')
      : 'row'
    void moveQueuedRow(row, delta, focusMode)
    return
  }
  // Las teclas de un botón de la fila son del botón.
  if ((event.target as HTMLElement).closest('button') ) return
  const index = listItems.value.findIndex(item => item.id === row.id)
  switch (event.key) {
    case 'Enter':
    case ' ':
      event.preventDefault()
      selectedId.value = row.id
      break
    case 'ArrowDown':
      event.preventDefault()
      focusRowAt(index + 1)
      break
    case 'ArrowUp':
      event.preventDefault()
      focusRowAt(index - 1)
      break
    case 'Home':
      event.preventDefault()
      focusRowAt(0)
      break
    case 'End':
      event.preventDefault()
      focusRowAt(listItems.value.length - 1)
      break
    case 'Escape':
      if (selectedId.value !== null) {
        event.preventDefault()
        selectedId.value = null
      }
      break
    case 'Delete':
      if (row.status !== 'downloading') {
        event.preventDefault()
        void removeQueueItem(row.id)
      }
      break
    case 'r':
    case 'R':
      if (row.status === 'failed' && !event.ctrlKey && !event.metaKey && !event.altKey) {
        event.preventDefault()
        void retryItem(row.id)
      }
      break
  }
}

async function copyReport() {
  if (!selected.value) return
  try {
    await copyText(buildDownloadReport(selected.value.row, selected.value.item))
    toast.success('Report copied')
  } catch {
    toast.error('Could not copy the report', 'Click Copy again, or open Logs and export the log to a file instead.')
  }
}

// Drag-and-drop y reordenación accesible de la cola: por id, así vale también con la lista filtrada.
const draggedId = ref<number | null>(null)
const isReorderingQueue = ref(false)
const {
  statusMessage: downloadsReorderStatus,
  announceMove: announceQueueMove,
  restoreFocus: restoreQueueRowFocus,
} = useListReorder()

const queuedIndexById = computed(() => {
  const map = new Map<number, number>()
  queuedItemsRaw.value.forEach((item, index) => {
    map.set(item.id, index)
  })
  return map
})

function scrollRowIdIntoView(rowId: number) {
  const idx = listItems.value.findIndex(item => item.id === rowId)
  if (idx === -1) return
  const container = listRef.value
  if (!container) return
  const top = idx * rowHeight.value
  const view = container.clientHeight || INITIAL_VIEWPORT
  if (top < container.scrollTop) scrollToOffset(top)
  else if (top + rowHeight.value > container.scrollTop + view) scrollToOffset(top + rowHeight.value - view)
}

async function commitQueueReorder(
  orderedIds: number[],
  movedRowId: number,
  movedTitle: string,
  newQueuedIndex: number,
  focusMode?: 'row' | ReorderDirection,
) {
  if (isReorderingQueue.value) return
  isReorderingQueue.value = true
  try {
    await reorderQueue(orderedIds)
    await fetchData()
    toast.success('Queue order updated')
    announceQueueMove(movedTitle, newQueuedIndex, orderedIds.length)
    isReorderingQueue.value = false
    if (focusMode) {
      await restoreQueueRowFocus(
        () => {
          const rowEl = listRef.value?.querySelector<HTMLElement>(`[data-row-id="${movedRowId}"]`)
          return focusMode === 'row'
            ? rowEl
            : resolveReorderFocusTarget(rowEl, focusMode)
        },
        { scrollIntoView: () => scrollRowIdIntoView(movedRowId) },
      )
    }
  } catch (e) {
    toast.error('Could not reorder the queue', String(e))
  } finally {
    isReorderingQueue.value = false
  }
}

async function moveQueuedRow(
  row: DownloadRow,
  delta: -1 | 1,
  focusMode: 'row' | ReorderDirection = delta < 0 ? 'prev' : 'next',
) {
  if (row.status !== 'queued' || isReorderingQueue.value) return
  const orderedIds = queuedItemsRaw.value.map(item => item.id)
  const from = orderedIds.indexOf(row.id)
  const to = computeAdjacentIndex(from, orderedIds.length, delta)
  if (to === null) return
  const nextIds = moveItemInList(orderedIds, from, to)
  await commitQueueReorder(nextIds, row.id, row.title, to, focusMode)
}

async function onDrop(target: DownloadRow) {
  const dragged = draggedId.value
  draggedId.value = null
  if (dragged === null || dragged === target.id || target.status !== 'queued') return

  const orderedIds = queuedItemsRaw.value.map(item => item.id)
  const from = orderedIds.indexOf(dragged)
  const to = orderedIds.indexOf(target.id)
  if (from === -1 || to === -1) return
  const draggedItem = queuedItemsRaw.value[from]
  const nextIds = moveItemInList(orderedIds, from, to)
  await commitQueueReorder(nextIds, dragged, draggedItem ? itemTitle(draggedItem) : target.title, to)
}

function applyQueueStats(stats: ExtendedQueueStats | null | undefined) {
  if (stats) queueStats.value = stats
}

/** Tarjetas y estado del worker sin releer la cola entera. */
async function refreshStats() {
  try {
    const [stats, worker] = await Promise.all([queueApi.getQueueStats(), queueApi.getWorkerStatus()])
    applyQueueStats(stats)
    workerStatus.value = worker
  } catch (e) {
    console.error('Failed to refresh queue stats:', e)
  }
}

// Frescura. La vista vive en KeepAlive (keepAliveViews.ts): onMounted corre una
// vez y los eventos solo traen filas ya conocidas. Sin estas reglas la cola, las
// tarjetas y los jobs se quedaban con la primera lectura (prueba 2026-11-30).
// Oculta no trabaja: anota la recarga pendiente y la hace una vez al volver.
const REFRESH_DEBOUNCE_MS = 400
let viewActive = false
// 'stats': tarjetas y worker. 'new': además, las filas posteriores a la última
// conocida y los jobs (sin releer la cola entera). 'new-work': además de esas,
// el conjunto de trabajo completo (#609-A4: un reintento reencola filas con id
// menor que el watermark y `id > ?` no las trae). 'full': todo, con auditoría.
type RefreshKind = 'stats' | 'new' | 'new-work' | 'full'
const REFRESH_RANK: Record<RefreshKind, number> = { stats: 1, new: 2, 'new-work': 3, full: 4 }
let pendingRefresh: RefreshKind | null = null
let refreshTimer: ReturnType<typeof setTimeout> | null = null

function requestRefresh(kind: RefreshKind) {
  if (!pendingRefresh || REFRESH_RANK[kind] > REFRESH_RANK[pendingRefresh]) pendingRefresh = kind
  if (!viewActive || refreshTimer) return
  refreshTimer = setTimeout(() => {
    refreshTimer = null
    void runPendingRefresh()
  }, REFRESH_DEBOUNCE_MS)
}

/**
 * Final que llegó por evento (completada, cancelada o fallida), por fila. Una
 * recarga que salió antes del final trae la foto vieja («downloading»); sin
 * esto la fila se quedaba como activa para siempre (video del 2026-12-01: 16
 * «activas» con 3 hilos). Un evento de inicio posterior (reintento) lo borra.
 */
const terminalSeen = new Map<number, { status: string; message: string | null }>()

function applyTerminalSeen<T extends { id: number; status: string; error_message?: string | null }>(rows: T[]): T[] {
  if (terminalSeen.size === 0) return rows
  for (const row of rows) {
    const seen = terminalSeen.get(row.id)
    if (seen && (row.status === 'downloading' || row.status === 'queued' || row.status === 'pending')) {
      row.status = seen.status
      if (seen.message && !row.error_message) row.error_message = seen.message
    }
  }
  return rows
}

/**
 * Filas terminadas en vivo que aún no se han releído: la calidad y la fuente
 * entregadas (#736) y la clase del fallo (#766) solo las tiene la fila.
 */
const rowsToReload = new Set<number>()

/** Relee esas filas con lo que el backend verificó en disco. */
async function reloadTerminalRows() {
  if (rowsToReload.size === 0) return
  const ids = [...rowsToReload]
  rowsToReload.clear()
  try {
    let statusChanged = false
    for (const row of applyTerminalSeen(await queueApi.getQueueRows(ids))) {
      const item = queueItemsById.get(row.id)
      if (item) {
        const prevStatus = rowStatus(item)
        Object.assign(item, row)
        if (rowStatus(item) !== prevStatus) statusChanged = true
      }
    }
    if (statusChanged) structureTick.value += 1
    progressTick.value += 1
  } catch (e) {
    console.error('Failed to reload finished rows:', e)
  }
}

async function runPendingRefresh() {
  const kind = pendingRefresh
  pendingRefresh = null
  // Una lectura completa ya trae esas filas; las demás no releen el historial.
  if (kind === 'full') rowsToReload.clear()
  else await reloadTerminalRows()
  if (kind === 'full') await fetchData()
  else if (kind === 'new' || kind === 'new-work') await fetchNewRows(kind === 'new-work')
  else if (kind === 'stats') await refreshStats()
}

function isHistoryRow(item: EnrichedQueueItem): boolean {
  const status = rowStatus(item)
  return status !== 'downloading' && status !== 'queued'
}

/**
 * Filas que la vista aún no tiene, más tarjetas y jobs.
 *
 * #609-A4: con `includeWorkingSet`, además releer activos y en cola sin
 * filtro de id. Un reintento reencola filas conservando su id; si quedó por
 * debajo del watermark de la última lectura, `id > ?` no las trae nunca y la
 * fila desaparecería de la vista.
 */
async function fetchNewRows(includeWorkingSet = false) {
  const known = rawQueueItems.value
  const lastKnownId = maxKnownQueueId
  try {
    const workingRead: Promise<EnrichedQueueItem[][]> = includeWorkingSet
      ? Promise.all([queueApi.getQueue('downloading'), queueApi.getQueue('queued', HISTORY_PAGE)])
      : Promise.resolve([])
    const [rows, working] = await Promise.all([
      queueApi.getQueue(undefined, HISTORY_PAGE, lastKnownId, true),
      workingRead,
      refreshStats(),
      loadJobs(),
    ])
    const fresh = applyTerminalSeen(rows.filter(item => !queueItemsById.has(item.id)))
    if (includeWorkingSet) {
      // La copia recién leída manda (mergeQueueRows: el último grupo gana);
      // terminalSeen se aplica después, sobre las copias ganadoras.
      setRawQueueItems(applyTerminalSeen(mergeQueueRows(known, ...working, fresh)))
    } else if (fresh.length > 0) {
      // D-02: el historial nuevo va delante, como en las páginas (nuevo → viejo).
      const finished = fresh.filter(item => isHistoryRow(item)).sort((a, b) => b.id - a.id)
      setRawQueueItems([...finished, ...known, ...fresh.filter(item => !isHistoryRow(item))])
    }
  } catch (e) {
    console.error('Failed to fetch new queue rows:', e)
  }
}

function cancelScheduledRefresh() {
  if (refreshTimer) {
    clearTimeout(refreshTimer)
    refreshTimer = null
  }
}

/**
 * #601: une las lecturas por estado en una cola sin duplicados. Dos consultas
 * concurrentes pueden ver la misma fila en dos estados (cambió de estado
 * entre ambas): manda la última copia, la instantánea más reciente.
 */
function mergeQueueRows(...groups: EnrichedQueueItem[][]): EnrichedQueueItem[] {
  const byId = new Map<number, EnrichedQueueItem>()
  for (const group of groups) {
    for (const row of group) byId.set(row.id, row)
  }
  return [...byId.values()]
}

// Fetch data
// #601: activos y en cola se leen completos (el conjunto de trabajo real);
// el historial llega en ventana de HISTORY_PAGE filas por estado, de lo más
// nuevo a lo más viejo (D-02), y los contadores reales están en
// get_queue_stats. Leer la cola entera costaba ~3 s de IPC con una cola de
// 38.000 filas y se repetía en cada reactivación de KeepAlive.
function readHistoryPage(status: HistoryStatus, beforeId?: number) {
  return queueApi.getQueue(status, HISTORY_PAGE, undefined, false, { beforeId })
}

const exhaustedByStatus: Record<PagedStatus, typeof completedExhausted> = {
  queued: queuedExhausted,
  complete: completedExhausted,
  failed: failedExhausted,
  cancelled: cancelledExhausted,
}

function oldestId(rows: EnrichedQueueItem[]): number | undefined {
  return rows.reduce<number | undefined>((min, item) => (min === undefined || item.id < min ? item.id : min), undefined)
}

function newestId(rows: EnrichedQueueItem[]): number | undefined {
  return rows.reduce<number | undefined>((max, item) => (max === undefined || item.id > max ? item.id : max), undefined)
}

async function fetchData() {
  loading.value = true
  loadError.value = null
  // #609-A3: la lectura reemplaza el historial cargado; una página de «Show
  // More» o consulta filtrada en vuelo que llegue después ya no pertenece.
  bumpHistoryGeneration()
  cancelScheduledSearch()
  filterRequest += 1
  try {
    const [active, queued, scheduled, failed, completed, cancelled, stats, worker] = await Promise.all([
      queueApi.getQueue('downloading'),
      queueApi.getQueue('queued', HISTORY_PAGE),
      queueApi.getQueue('retry_scheduled'),
      readHistoryPage('failed'),
      readHistoryPage('complete'),
      readHistoryPage('cancelled'),
      queueApi.getQueueStats(),
      queueApi.getWorkerStatus(),
    ])

    setRawQueueItems(applyTerminalSeen(mergeQueueRows(active, queued, scheduled, failed, completed, cancelled)))
    filterOnlyIds = new Set()
    searchCapped.value = false
    queuedExhausted.value = queued.length < HISTORY_PAGE
    queuedCursor = undefined
    const pages = { complete: completed, failed, cancelled }
    for (const status of ['complete', 'failed', 'cancelled'] as const) {
      exhaustedByStatus[status].value = pages[status].length < HISTORY_PAGE
      // #609-A2: el cursor nace de la página cargada, no de la vista completa.
      historyCursor[status] = oldestId(pages[status])
    }
    applyQueueStats(stats)
    workerStatus.value = worker
    if (showQueueReport.value) void loadAudit()
    const activeFilterQuery = buildServerFilterQuery()
    if (activeFilterQuery && !relevantStatusesExhausted(activeFilterQuery)) {
      searching.value = true
      void queryFilteredHistory(activeFilterQuery)
    } else {
      searching.value = false
    }
    await loadJobs()
  } catch (e) {
    // Without flagging it, zero counters read as "no downloads".
    loadError.value = String(e)
    console.error('Failed to fetch queue data:', e)
  } finally {
    loading.value = false
  }
}

/** D-07: los números del informe salen de la base y del disco; solo al mirarlo. */
async function loadAudit() {
  try {
    auditReport.value = (await auditDownloadQueue()) ?? null
  } catch (e) {
    toast.error('Could not build the queue report', String(e))
  }
}

function toggleQueueReport() {
  showQueueReport.value = !showQueueReport.value
  if (showQueueReport.value) void loadAudit()
}

/** #601: pide la página siguiente de un estado paginado (cola o historial). */
async function showMoreHistory(status: PagedStatus) {
  await fetchNextHistoryPage(status)
}

/** Una petición de página por estado en vuelo: dos «Show More» concurrentes
 * (o un «Show More» y el relleno de filtros) comparten la misma promesa y el
 * cursor avanza una sola vez, sin saltarse páginas. */
const historyPageInFlight: Partial<Record<PagedStatus, Promise<boolean>>> = {}

function fetchNextHistoryPage(status: PagedStatus): Promise<boolean> {
  const inFlight = historyPageInFlight[status]
  if (inFlight) return inFlight
  const job = doFetchHistoryPage(status).finally(() => {
    delete historyPageInFlight[status]
  })
  historyPageInFlight[status] = job
  return job
}

/** Filas que solo están cargadas porque las trajo un filtro en el backend. */
let filterOnlyIds = new Set<number>()

/** Añade las filas que la vista aún no tiene. */
function appendUnknownRows(rows: EnrichedQueueItem[]): number[] {
  const add = rows.filter(item => !queueItemsById.has(item.id))
  if (add.length === 0) return []
  rawQueueItems.value = [...rawQueueItems.value, ...add]
  for (const item of add) {
    queueItemsById.set(item.id, item)
    if (item.id > maxKnownQueueId) maxKnownQueueId = item.id
  }
  structureTick.value += 1
  return add.map(item => item.id)
}

/** Quita lo que trajeron los filtros: esas filas van debajo de las páginas aún sin
 * cargar y, si se quedaran, el historial dejaría de ir de nuevo a viejo. */
function dropFilterRows() {
  if (filterOnlyIds.size === 0) return
  setRawQueueItems(rawQueueItems.value.filter(item => !filterOnlyIds.has(item.id)))
  filterOnlyIds = new Set()
}

/** Una página de historial entra por delante de los resultados de filtro. */
function appendHistoryPage(rows: EnrichedQueueItem[]): number[] {
  if (filterOnlyIds.size > 0) {
    const inPage = new Set(rows.map(item => item.id))
    const current = rawQueueItems.value
    const loaded = current.filter(item => !filterOnlyIds.has(item.id))
    const hits = current.filter(item => filterOnlyIds.has(item.id) && !inPage.has(item.id))
    filterOnlyIds = new Set(hits.map(item => item.id))
    const known = new Set(loaded.map(item => item.id))
    const added = rows.filter(item => !known.has(item.id))
    setRawQueueItems([...loaded, ...added, ...hits])
    return added.map(item => item.id)
  }
  return appendUnknownRows(rows)
}

/**
 * Trae la página siguiente de un estado paginado (cola o historial) con su
 * cursor guardado (#609-A2). Devuelve true si trajo filas nuevas; una página
 * corta marca el estado agotado.
 */
async function doFetchHistoryPage(status: PagedStatus): Promise<boolean> {
  // #609-A3: si el historial se limpia o se reemplaza mientras la página vuela,
  // la respuesta ya no pertenece y se descarta entera.
  const generation = historyGeneration
  if (status === 'queued') {
    try {
      let addedTotal = 0
      while (true) {
        const prevCursor = queuedCursor
        const fresh = applyTerminalSeen(
          await queueApi.getQueue('queued', HISTORY_PAGE, queuedCursor, true),
        )
        if (generation !== historyGeneration) return false
        if (fresh.length < HISTORY_PAGE) queuedExhausted.value = true
        if (fresh.length === 0) break
        const nextCursor = newestId(fresh)
        queuedCursor = nextCursor
        const added = appendHistoryPage(fresh)
        addedTotal += added.length
        if (added.length > 0 || queuedExhausted.value || nextCursor === prevCursor) {
          if (nextCursor === prevCursor && added.length === 0) queuedExhausted.value = true
          break
        }
      }
      return addedTotal > 0
    } catch (e) {
      console.error('Failed to load more queued items:', e)
      return false
    }
  }
  try {
    const fresh = applyTerminalSeen(await readHistoryPage(status, historyCursor[status]))
    if (generation !== historyGeneration) return false
    if (fresh.length < HISTORY_PAGE) exhaustedByStatus[status].value = true
    if (fresh.length > 0) {
      historyCursor[status] = oldestId(fresh)
      appendHistoryPage(fresh)
    }
    return fresh.length > 0
  } catch (e) {
    console.error('Failed to load more queue history:', e)
    return false
  }
}

// D-31: texto, trabajo, servicio y causa se filtran en el backend en una sola
// consulta acotada; antes los filtros de trabajo/servicio/causa releían el
// historial entero de 250 en 250.
let searchTimer: ReturnType<typeof setTimeout> | null = null
let filterRequest = 0

function cancelScheduledSearch() {
  if (searchTimer) {
    clearTimeout(searchTimer)
    searchTimer = null
  }
}

function failureClassesForCause(cause: FailureCause): string[] {
  const fromChips = causeChips.value.find(c => c.cause === cause)?.classes
  if (fromChips && fromChips.length > 0) return fromChips
  return classesForCause(cause)
}

function buildServerFilterQuery(): QueueHistoryQuery | null {
  const query: QueueHistoryQuery = {}
  const needle = searchQuery.value.trim()
  if (needle) query.search = needle
  if (jobFilter.value !== null) query.jobId = jobFilter.value
  if (serviceFilter.value) query.service = serviceFilter.value
  if (causeFilter.value) query.failureClasses = failureClassesForCause(causeFilter.value)
  return Object.keys(query).length > 0 ? query : null
}

function relevantStatusesExhausted(query: QueueHistoryQuery): boolean {
  if (query.failureClasses && query.failureClasses.length > 0) {
    return failedExhausted.value
  }
  return Object.values(exhaustedByStatus).every(flag => flag.value)
}

async function queryFilteredHistory(query: QueueHistoryQuery) {
  const request = ++filterRequest
  const generation = historyGeneration
  try {
    const rows = applyTerminalSeen(
      await queueApi.getQueue(undefined, SEARCH_LIMIT, undefined, false, query),
    )
    if (request !== filterRequest || generation !== historyGeneration) return
    searchCapped.value = rows.length >= SEARCH_LIMIT
    for (const id of appendUnknownRows(rows)) filterOnlyIds.add(id)
  } catch (e) {
    if (request === filterRequest) toast.error('Could not search the queue', String(e))
  } finally {
    if (request === filterRequest) searching.value = false
  }
}

function syncFilteredHistory(debounce: boolean) {
  cancelScheduledSearch()
  filterRequest += 1
  searchCapped.value = false
  dropFilterRows()
  const query = buildServerFilterQuery()
  // Con los estados relevantes ya cargados en memoria, el filtro local basta.
  if (!query || relevantStatusesExhausted(query)) {
    searching.value = false
    return
  }
  searching.value = true
  if (debounce) {
    searchTimer = setTimeout(() => void queryFilteredHistory(query), SEARCH_DEBOUNCE_MS)
  } else {
    void queryFilteredHistory(query)
  }
}

watch(searchQuery, () => syncFilteredHistory(true))
watch([jobFilter, serviceFilter, causeFilter], () => syncFilteredHistory(false))

/**
 * Handle progress event with max 4 updates/sec per track throttling and live telemetry calculation
 */
function handleProgressEvent(event: DownloadProgressEventPayload | null | undefined) {
  if (!event) return
  
  const queueId = event.queue_id ? parseInt(String(event.queue_id), 10) : (event.id ? parseInt(String(event.id), 10) : (event.item_id ? parseInt(String(event.item_id), 10) : undefined))
  if (queueId === undefined || isNaN(queueId)) return

  const hasTotalBytes = typeof event.total_bytes === 'number' && event.total_bytes > 0
  const totalBytes = hasTotalBytes ? event.total_bytes : (event.total_bytes === null ? null : undefined)
  const rawPercent = typeof event.percent === 'number' ? event.percent : (typeof event.progress_percent === 'number' ? event.progress_percent : (typeof event.percentage === 'number' ? event.percentage : undefined))
  const percent = event.total_bytes === null && (event.percent === null || event.percent === undefined) ? null : (typeof rawPercent === 'number' ? rawPercent : null)

  const status = event.status || (event.phase && ['complete', 'failed', 'cancelled', 'downloading', 'started'].includes(event.phase) ? event.phase : 'downloading')
  const isTerminal = event.terminal === true || status === 'completed' || status === 'complete' || status === 'failed' || status === 'cancelled' || status === 'stale_source' || status === 'error' || status === 'rejected_quality' || status === 'skipped'
  const isInitial = status === 'started' || (percent !== null && percent === 0)

  const now = Date.now()
  const lastTime = lastProgressTimestamps.get(queueId) || 0

  // Calculate delta progress for throughput calculation
  const prevPerc = prevItemProgress.get(queueId) ?? 0
  const currentPerc = percent ?? 0
  const deltaPerc = Math.max(0, currentPerc - prevPerc)
  prevItemProgress.set(queueId, currentPerc)

  const estTrackBytes = 25 * 1024 * 1024
  const deltaBytes = typeof event.bytes_downloaded === 'number'
    ? Math.max(0, event.bytes_downloaded - (event.prev_bytes || 0))
    : (deltaPerc / 100) * estTrackBytes

  if (deltaBytes > 0) {
    progressSamples.push({ time: now, bytes: deltaBytes })
  }

  // Prune samples older than 3.5 seconds
  const cutoff = now - 3500
  while (progressSamples.length > 0 && progressSamples[0].time < cutoff) {
    progressSamples.shift()
  }

  // D-05: la velocidad total es la suma de las filas activas que traen la suya;
  // antes cada evento la sustituía por la de una sola pista.
  const item = queueItemsById.get(queueId)
  if (typeof event.instant_kbps === 'number' && event.instant_kbps > 0) {
    if (item) item.instant_kbps = event.instant_kbps
    let sum = 0
    for (const active of activeDownloads.value) {
      if (typeof active.instant_kbps === 'number') sum += active.instant_kbps
    }
    throughputSample = Math.round(sum)
  } else if (progressSamples.length > 1) {
    const durationSec = Math.max(0.5, (now - progressSamples[0].time) / 1000)
    const totalBytesInWindow = progressSamples.reduce((sum, s) => sum + s.bytes, 0)
    const instantKbps = (totalBytesInWindow / durationSec) / 1024
    throughputSample = Math.round(
      throughputSample === 0 ? instantKbps : (throughputSample * 0.65 + instantKbps * 0.35)
    )
  }

  if (isTerminal) {
    // D-32: el 100 % es el fin de la transferencia, no de la entrega: aún
    // faltan validar, etiquetar y la puerta de entrega.
    const final = status === 'completed' || status === 'complete'
      ? 'complete'
      : status === 'cancelled' || status === 'skipped' ? 'cancelled' : 'failed'
    terminalSeen.set(queueId, {
      status: final,
      message: event.message || (typeof event.error === 'string' ? event.error : null),
    })
  } else if (status === 'started' || isInitial) {
    terminalSeen.delete(queueId)
  }

  // Una fila que la vista no tiene (job lanzado desde otra vista, o encolado
  // después de la última lectura) solo aparece releyendo la cola. Si su id no
  // supera el watermark de lo conocido, `id > ?` no la trae nunca (#609-A4:
  // filas reencoladas por un reintento): hace falta releer el conjunto de
  // trabajo, activos y en cola.
  if (!item) {
    const lastKnownId = maxKnownQueueId
    requestRefresh(lastKnownId > 0 && queueId <= lastKnownId ? 'new-work' : 'new')
  } else if (isTerminal) {
    requestRefresh('stats')
  }
  const prevPhase = item?.phase
  const isPhaseChange = Boolean(event.phase && event.phase !== prevPhase)

  // Apply throttle for intermediate progress events (max 4 per sec = 250ms), but NEVER drop phase transitions
  if (!isTerminal && !isInitial && !isPhaseChange && now - lastTime < PROGRESS_THROTTLE_MS) {
    return
  }

  lastProgressTimestamps.set(queueId, now)
  if (isTerminal) {
    lastProgressTimestamps.delete(queueId)
    prevItemProgress.delete(queueId)
  }

  if (item) {
    if (percent !== null) {
      item.progress_percent = percent
      item.percent = percent
    } else {
      item.percent = null
    }

    if (typeof event.bytes_downloaded === 'number') {
      item.bytes_downloaded = event.bytes_downloaded
    }
    if (totalBytes !== undefined) {
      item.total_bytes = totalBytes
    }
    if (typeof event.instant_kbps === 'number') {
      item.instant_kbps = event.instant_kbps
    }
    if (typeof event.average_kbps === 'number') {
      item.average_kbps = event.average_kbps
    }
    if (event.phase) {
      item.phase = event.phase
    }
    if (event.message) {
      item.message = event.message
    }
    if (event.phase_timings) {
      item.phase_timings = event.phase_timings
    }

    // Maintain timeline without losing fast events
    if (!item.timeline) {
      item.timeline = []
    }
    const timelinePhase = event.phase || status
    const timeline = item.timeline
    const lastEntry = timeline.length > 0 ? timeline[timeline.length - 1] : null
    if (!lastEntry || lastEntry.phase !== timelinePhase) {
      timeline.push({
        phase: timelinePhase,
        timestamp: now,
        message: event.message,
      })
    }

    const prevStatus = item.status
    if (status === 'completed' || status === 'complete') {
      item.status = 'complete'
      item.progress_percent = 100
      item.percent = 100
      item.completed_at = new Date().toISOString()
      // #736/#737: el evento no trae calidad ni fuente; salen de la fila.
      rowsToReload.add(queueId)
    } else if (status === 'skipped') {
      // Omitida por falta de fuente: no es un fallo de descarga.
      item.status = 'cancelled'
      item.failure_class = 'no_provider'
      item.error_message = event.message || null
    } else if (status === 'cancelled') {
      // ADR-0022: cancelar no es fallar; el estado llega tal cual desde el backend.
      item.status = 'cancelled'
      item.error_message = event.message || (typeof event.error === 'string' ? event.error : null) || 'Download cancelled by user'
    } else if (status === 'failed' || status === 'stale_source' || status === 'error' || status === 'rejected_quality' || (isTerminal && status !== 'downloading')) {
      // D-01: cualquier otro estado terminal (requires_auth, not_found…) es un
      // fallo; antes la fila se quedaba en Active como «Downloading».
      item.status = 'failed'
      item.error_message = event.message || (typeof event.error === 'string' ? event.error : null) || 'Download failed'
      // El evento no trae la clase del fallo; sale de la fila (#766).
      rowsToReload.add(queueId)
    } else if (status === 'started' || status === 'downloading') {
      item.status = 'downloading'
    }

    const statusChanged = item.status !== prevStatus
    if (statusChanged) {
      if (viewActive) structureTick.value += 1
      else pendingStructureFlush = true
    }

    // Items are plain: structural computeds only recompute on `structureTick`
    // (status/membership changes), while progress-sensitive computeds react to
    // the throttled `progressTick` flush.
    scheduleProgressFlush(isTerminal || isPhaseChange || statusChanged)
  }
}

// Actions
async function pauseAll() {
  isProcessing.value = true
  try {
    await queueApi.pauseWorker()
    if (workerStatus.value) {
      workerStatus.value.paused = true
    }
    toast.info('Paused', 'Download queue paused')
  } catch (e) {
    toast.error('Failed to pause', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function resumeAll() {
  isProcessing.value = true
  try {
    await queueApi.resumeWorker()
    if (workerStatus.value) {
      workerStatus.value.paused = false
    }
    toast.success('Resumed', 'Download queue resumed')
  } catch (e) {
    toast.error('Failed to resume', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function togglePause() {
  if (isPaused.value) {
    await resumeAll()
  } else {
    await pauseAll()
  }
}

async function clearCompleted() {
  if (isProcessing.value) return
  const count = totalCompletedCount.value
  if (count === 0) return
  const confirmed = await confirmDestructive(`Clear ${count.toLocaleString()} completed downloads from the queue? Downloaded files will remain on disk.`, {
    title: 'Clear Completed Downloads',
    confirmLabel: 'Clear completed'
  })
  if (confirmed !== true) return

  isProcessing.value = true
  try {
    // #609-A3: el historial cambia ya; una página de «Show More» en vuelo que
    // llegue después de la limpieza se descarta.
    bumpHistoryGeneration()
    await queueApi.clearQueue('complete')
    await fetchData()
    toast.success('Completed downloads cleared')
  } catch (e) {
    // D-14: un fallo ya no queda solo en la consola.
    toast.error('Could not clear completed downloads', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function clearPendingQueue() {
  const count = queuedCount.value
  if (count === 0) return
  const retryNote = (queueStats.value.retry_scheduled ?? 0) > 0
    ? ' Downloads waiting for an automatic retry stay in Failed and are not retried.'
    : ''
  const confirmed = await confirm(`Cancel ${count.toLocaleString()} queued download${count === 1 ? '' : 's'}? Queued tracks move to Cancelled, where you can queue them again.${retryNote}`, {
    title: 'Cancel Queued Downloads',
    variant: 'warning',
    confirmLabel: 'Cancel downloads',
  })
  if (confirmed !== true) return
  
  isProcessing.value = true
  try {
    const cancelled = await queueApi.clearQueue('queued')
    await fetchData()
    toast.success(`Cancelled ${cancelled.toLocaleString()} queued download${cancelled === 1 ? '' : 's'}`)
  } catch (e) {
    toast.error('Could not cancel the queued downloads', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function removeQueueItem(id: number) {
  const confirmed = await confirmDestructive('Remove this track from the queue?', {
    title: 'Remove Track',
    confirmLabel: 'Remove track'
  })
  if (confirmed !== true) return
  
  isProcessing.value = true
  try {
    await queueApi.removeFromQueue(id)
    if (selectedId.value === id) selectedId.value = null
    setRawQueueItems(rawQueueItems.value.filter(q => q.id !== id))
    lastProgressTimestamps.delete(id)
  } catch (e) {
    toast.error('Could not remove the track from the queue', String(e))
  } finally {
    isProcessing.value = false
  }
}

/** D-08: cancela una descarga en curso; la fila queda Cancelled y se puede reencolar. */
async function cancelActiveItem(id: number) {
  const confirmed = await confirm('Cancel this download? The transfer stops and the track is marked Cancelled.', {
    title: 'Cancel Download',
    variant: 'warning',
    confirmLabel: 'Cancel download',
  })
  if (confirmed !== true) return
  isProcessing.value = true
  try {
    await queueApi.cancelItem(id)
    const item = queueItemsById.get(id)
    if (item && item.status !== 'cancelled') {
      item.status = 'cancelled'
      structureTick.value += 1
    }
    lastProgressTimestamps.delete(id)
    requestRefresh('stats')
    scheduleProgressFlush(true)
  } catch (e) {
    toast.error('Could not cancel the download', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function showInFolder(trackId: number) {
  if (!trackId) return
  try {
    await libraryApi.showInFolder(trackId)
  } catch (e) {
    toast.error('Could not open folder', String(e))
  }
}

async function retryFailed() {
  isProcessing.value = true
  try {
    // #609-A3: el historial de fallidos cambia ya; ver clearCompleted.
    bumpHistoryGeneration()
    const retried = await queueApi.retryAllFailed()
    lastProgressTimestamps.clear()
    // Las filas reencoladas no deben volver a pintarse con su fallo anterior.
    for (const [id, seen] of terminalSeen) if (seen.status === 'failed') terminalSeen.delete(id)
    await fetchData()
    if (retried > 0) toast.success(`Retrying ${retried.toLocaleString()} failed ${retried === 1 ? 'download' : 'downloads'}`)
    else toast.info('Nothing to retry: those tracks are already in the queue')
  } catch (e) {
    toast.error('Could not retry the failed downloads', String(e))
  } finally {
    isProcessing.value = false
  }
}

/**
 * #617: acción explícita (nunca automática) para limpiar las filas completadas
 * cuyo fichero ya no existe. Primero cuenta en el backend y muestra el número;
 * solo borra filas de `download_queue` después de la confirmación del usuario.
 */
async function cleanMissingDownloadRows() {
  if (isProcessing.value) return
  isProcessing.value = true
  missingRowsNotice.value = ''
  try {
    const count = await queueApi.countMissingDownloadFiles()
    if (count === 0) {
      missingRowsNotice.value = 'No missing files'
      toast.info('No missing files', 'Every completed row still has its file on disk.')
      return
    }

    missingRowsNotice.value = `${count.toLocaleString()} row${count === 1 ? '' : 's'} without file`
    const confirmed = await confirmDestructive(
      `Remove ${count.toLocaleString()} completed row${count === 1 ? '' : 's'} whose file no longer exists? Files on disk and the downloads ledger are not touched.`,
      { title: 'Clean rows without file', confirmLabel: 'Remove rows' }
    )
    if (confirmed !== true) return

    // #609-A3: el historial cambia y una página de «Show More» en vuelo que
    // llegue después ya no pertenece.
    bumpHistoryGeneration()
    const removed = await queueApi.removeMissingDownloadRows()
    lastProgressTimestamps.clear()
    await fetchData()
    missingRowsNotice.value = removed === 0
      ? 'No missing files'
      : `${removed.toLocaleString()} row${removed === 1 ? '' : 's'} removed`
    toast.success(
      'Rows cleaned',
      `${removed.toLocaleString()} completed row${removed === 1 ? '' : 's'} without a file removed; files on disk were not touched.`
    )
  } catch (e) {
    toast.error('Could not clean rows without file', String(e))
  } finally {
    isProcessing.value = false
  }
}

// WF-DL-01: the backend only deletes `status = 'failed'`; completed and
// in-progress items are not part of that DELETE. The count shown and the one in
// the dialog are the total failed downloads, not the subset that passes the search filter.
async function clearFailed() {
  if (isProcessing.value) return
  const count = allFailedCount.value
  if (count === 0) return
  // D-03: los que tienen un reintento automático programado se nombran: borrarlos lo cancela.
  const scheduled = Math.max(retryScheduledCount.value, queuedItemsRaw.value.filter(item => scheduledRetryAt(item)).length)
  const scheduledNote = scheduled > 0
    ? ` ${scheduled.toLocaleString()} of them have an automatic retry scheduled; clearing them cancels it.`
    : ''
  const confirmed = await confirmDestructive(`Clear all ${count.toLocaleString()} failed downloads?${scheduledNote}`, {
    title: 'Clear Failed Downloads',
    confirmLabel: 'Clear failed downloads'
  })
  if (confirmed !== true) return

  isProcessing.value = true
  try {
    // #609-A3: el historial de fallidos cambia ya; ver clearCompleted.
    bumpHistoryGeneration()
    await queueApi.clearAllFailed()
    lastProgressTimestamps.clear()
    await fetchData()
    toast.success(`Cleared ${count.toLocaleString()} failed items`)
  } catch (e) {
    toast.error('Failed to clear failed downloads', String(e))
  } finally {
    isProcessing.value = false
  }
}

/** «Reintentar los de esta causa»: sobre toda la cola, no solo lo cargado. */
async function retryCause(classes: string[]) {
  if (isProcessing.value) return
  isProcessing.value = true
  try {
    bumpHistoryGeneration()
    const retried = await queueApi.retryFailedByClass(classes)
    lastProgressTimestamps.clear()
    for (const [id, seen] of terminalSeen) if (seen.status === 'failed') terminalSeen.delete(id)
    causeFilter.value = null
    await fetchData()
    if (retried === 0) toast.info('Nothing to retry', 'No failed download matches this filter anymore.')
    else toast.success(`Retrying ${retried.toLocaleString()} failed download${retried === 1 ? '' : 's'}`)
  } catch (e) {
    toast.error('Could not retry these downloads', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function retryItem(id: number) {
  try {
    await queueApi.retryItem(id)
    lastProgressTimestamps.delete(id)
    terminalSeen.delete(id)
    await fetchData()
  } catch (e) {
    toast.error('Could not retry this download', String(e))
  }
}

// Settings
const downloadSettings = useDownloadSettings()
const settings = downloadSettings.generalSettings

const loadDownloadSettings = async () => {
  try {
    await downloadSettings.loadSettings()
  } catch (e) {
    console.warn('Failed to load download settings:', e)
  }
}

// D-23: el menú «More» se cierra al pulsar fuera.
const moreMenuRef = ref<HTMLElement | null>(null)

function closeMoreMenuOnOutsideClick(event: Event) {
  if (!moreMenuRef.value?.contains(event.target as Node)) showSecondaryMenu.value = false
}

watch(showSecondaryMenu, (open) => {
  if (open) document.addEventListener('pointerdown', closeMoreMenuOnOutsideClick)
  else document.removeEventListener('pointerdown', closeMoreMenuOnOutsideClick)
})

let unlistenProgress: (() => void) | null = null
let unlistenJobProgress: (() => void) | null = null

// FE-10 / D-16: consume /downloads?filter=failed on mount, KeepAlive
// reactivation, and same-view navigation (notification links while already on
// /downloads).
useRouteQuery('filter', (value) => {
  if (value === 'failed') {
    viewFilter.value = 'failed'
  }
})

// Initialize
onMounted(async () => {
  // Sin KeepAlive (tests, o si sale del include) onActivated no llega nunca.
  viewActive = true

  await loadDownloadSettings()
  await fetchData()
  await loadJobAccounts()
  unlistenProgress = await on<DownloadProgressEventPayload>(TauriEvents.DOWNLOAD_PROGRESS, handleProgressEvent)
  unlistenJobProgress = await onDownloadJobProgress(handleDownloadJobProgress)
})

// onActivated también corre tras el primer montaje: esa lectura ya la hizo
// onMounted, así que la primera activación solo marca la vista como visible.
let activatedOnce = false
onActivated(() => {
  viewActive = true
  if (!activatedOnce) {
    activatedOnce = true
    if (pendingRefresh) requestRefresh(pendingRefresh)
    return
  }
  // Pintar lo aplicado mientras estaba oculta, antes de releer.
  flushProgress()
  for (const payload of hiddenJobProgress.values()) handleDownloadJobProgress(payload)
  hiddenJobProgress.clear()
  pendingRefresh = null
  void fetchData()
})

onDeactivated(() => {
  viewActive = false
  showSecondaryMenu.value = false
  cancelScheduledRefresh()
  cancelProgressFlush()
  // La siguiente activación relee todo; nada pendiente que conservar.
})

onUnmounted(() => {
  viewActive = false
  document.removeEventListener('pointerdown', closeMoreMenuOnOutsideClick)
  cancelScheduledSearch()
  cancelScheduledRefresh()
  cancelProgressFlush()
  if (unlistenProgress) {
    unlistenProgress()
    unlistenProgress = null
  }
  if (unlistenJobProgress) {
    unlistenJobProgress()
    unlistenJobProgress = null
  }
})
</script>

<style scoped>
.queue-grid {
  display: grid;
  grid-template-columns: 112px minmax(0, 1.5fr) minmax(0, 0.9fr) 104px 108px 172px minmax(0, 1.7fr);
  align-items: center;
  column-gap: 12px;
  padding: 0 var(--density-margin);
  white-space: nowrap;
}

.queue-row:hover {
  background: rgba(128, 128, 128, 0.08);
}

.row-hover {
  visibility: hidden;
}

.queue-row:hover .row-hover,
.queue-row:focus-within .row-hover {
  visibility: visible;
}

/* Sin Content-Length no hay porcentaje: rayas fijas, sin animación (#770). */
.indeterminate {
  background: repeating-linear-gradient(135deg, rgba(128, 128, 128, 0.7) 0 4px, transparent 4px 8px);
}

.more-item {
  display: block;
  width: 100%;
  min-height: 32px;
  padding: 6px 12px;
  text-align: left;
}

.more-item:hover {
  background: rgba(128, 128, 128, 0.12);
}

.more-item:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

/* X-47: KPI strip and queue columns respond to #page-content / list width. */
.downloads-kpi-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
}

.queue-speed-pill {
  min-width: min(14rem, 100%);
}

@container page-content (max-width: 959px) {
  .downloads-kpi-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@container page-content (max-width: 639px) {
  .downloads-kpi-grid {
    display: flex;
    flex-wrap: nowrap;
    overflow-x: auto;
    padding-block: var(--space-2);
    gap: var(--space-2);
  }

  .downloads-kpi-grid > * {
    flex: 0 0 12.5rem;
    min-width: 0;
    padding: var(--space-2) var(--space-3);
  }
}

/* D-18: a 1280 px las columnas fijas y el panel dejaban ~100 px para pista y álbum. */
.queue-list-column {
  container-type: inline-size;
}

@container (max-width: 1100px) {
  .queue-grid {
    grid-template-columns: 112px minmax(0, 1.8fr) 104px 128px minmax(0, 1.5fr);
  }

  .col-album,
  .col-requested {
    display: none;
  }
}

@container (max-width: 720px) {
  .queue-grid {
    grid-template-columns: 96px minmax(0, 1.4fr) minmax(0, 1fr);
  }

  .col-service,
  .col-delivered {
    display: none;
  }
}

@container (max-width: 520px) {
  .queue-grid {
    grid-template-columns: 28px minmax(0, 1.4fr) minmax(0, 1fr);
    column-gap: 8px;
    padding-inline: var(--space-3);
  }

  .col-status__label,
  .row-hover {
    display: none;
  }
}

@media (hover: none) {
  .row-hover {
    visibility: visible;
  }
}

@container page-content (max-width: 1180px) {
  .queue-split :deep(.download-detail) {
    position: absolute;
    inset: 0 0 0 auto;
    z-index: 20;
    box-shadow: var(--shadow-pop);
  }
}

@container page-content (max-width: 560px) {
  .queue-split :deep(.download-detail) {
    width: 100%;
    border-left: 0;
  }
}
</style>

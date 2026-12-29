<template>
  <section class="migration-preview-panel mt-6" data-testid="migration-preview-panel">
    <div class="flex flex-wrap items-center justify-between gap-3 mb-3">
      <div>
        <h3 class="text-lg font-bold text-ink">Paged preview</h3>
        <p class="text-xs text-ink-2 mt-1">
          {{ sourceLabel }} → {{ destinationLabel }} · counts by collection and destination, read without writing anything
        </p>
      </div>
      <div class="flex items-center gap-2">
        <button
          v-if="blockedReason"
          data-testid="preview-retry-preflight"
          type="button"
          class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control text-ink-2 hover:bg-elevated hover:text-ink transition-colors"
          @click="reload"
        >
          Re-check
        </button>
        <button
          v-if="cancelled"
          data-testid="preview-restart"
          type="button"
          class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg bg-accent text-on-accent hover:bg-accent-hover transition-colors"
          @click="reload"
        >
          Restart preview
        </button>
        <button
          data-testid="preview-cancel"
          type="button"
          :disabled="cancelled || (!loadingPage && !checkingPreflight && pages.length === 0)"
          class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg bg-error/10 text-error hover:bg-error/20 disabled:opacity-40 disabled:cursor-not-allowed transition-colors"
          @click="cancelPreview"
        >
          Cancel preview
        </button>
      </div>
    </div>

    <!-- Preflight: a failure blocks execution and shows every reason. -->
    <div
      v-if="blockedReason"
      data-testid="preview-preflight-blocked"
      class="rounded-xl border border-error/40 bg-error/5 p-4 mb-4"
    >
      <div class="flex items-start gap-3">
        <span class="material-symbols-outlined text-error text-[22px]">block</span>
        <div class="min-w-0">
          <p class="text-sm font-semibold text-error">Migration blocked by preflight</p>
          <p class="text-xs text-error mt-1 break-words" data-testid="preview-preflight-reason">{{ blockedReason }}</p>
          <p class="text-xs text-ink-2 mt-2">The job cannot start until every reason above is resolved.</p>
        </div>
      </div>
    </div>

    <div
      v-else-if="checkingPreflight"
      data-testid="preview-preflight-checking"
      class="flex items-center gap-2 rounded-xl border border-line bg-elevated p-3 mb-4 text-xs text-ink-2"
    >
      <span class="material-symbols-outlined animate-spin text-accent text-[18px]">progress_activity</span>
      Checking accounts and destination capabilities...
    </div>

    <div
      v-else-if="preflight && preflight.ready"
      data-testid="preview-preflight-ready"
      class="flex items-center gap-2 rounded-xl border border-ok/30 bg-ok/5 p-3 mb-4 text-xs text-ok"
    >
      <span class="material-symbols-outlined text-[18px]">check_circle</span>
      Preflight checks passed. Ready to review and start.
    </div>

    <!-- Counts by collection and by destination (first page only). -->
    <div v-if="sourceCounts.length > 0" class="grid grid-cols-2 sm:grid-cols-4 gap-3 mb-4" data-testid="preview-collection-counts">
      <div
        v-for="count in sourceCounts"
        :key="count.collection"
        :data-testid="`preview-collection-count-${count.collection}`"
        class="rounded-xl border border-line bg-surface p-3"
      >
        <p class="text-xs text-ink-2 uppercase tracking-wide">{{ collectionLabel(count.collection) }}</p>
        <p class="text-xl font-bold text-ink">{{ count.total.toLocaleString() }}</p>
        <p class="text-label-sm text-ink-2">in the source library</p>
      </div>
    </div>

    <div v-if="destinationCounts.length > 0" class="space-y-3 mb-4" data-testid="preview-destination-counts">
      <div
        v-for="destination in destinationCounts"
        :key="destination.destination_service"
        :data-testid="`preview-destination-${destination.destination_service}`"
        class="rounded-xl border border-line overflow-hidden bg-surface"
      >
        <div class="flex items-center justify-between gap-2 px-4 py-2.5 bg-elevated">
          <span class="text-sm font-semibold text-ink">
            {{ serviceDisplayName(destination.destination_service) }}
            <span class="text-xs font-normal text-ink-2">· {{ resolveAccountLabel(destination.destination_account_id) }}</span>
          </span>
          <span class="text-sm font-bold text-accent" :data-testid="`preview-destination-total-${destination.destination_service}`">
            {{ destination.total.toLocaleString() }} items
          </span>
        </div>
        <div class="divide-y divide-line">
          <div
            v-for="cell in destination.collections"
            :key="cell.collection"
            :data-testid="`preview-destination-${destination.destination_service}-${cell.collection}`"
            class="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2 text-xs"
          >
            <span class="font-medium text-ink-2 w-20">{{ collectionLabel(cell.collection) }}</span>
            <span class="text-ink-2">{{ cell.total.toLocaleString() }}</span>
            <span v-if="!cell.supported" class="px-2 py-0.5 rounded-full bg-elevated text-ink-2">not supported</span>
            <span v-else-if="!cell.requested" class="px-2 py-0.5 rounded-full bg-elevated text-ink-2">not selected</span>
            <span v-else class="px-2 py-0.5 rounded-full bg-ok/10 text-ok">included</span>
            <span v-if="cell.reason" class="text-warn">{{ cell.reason }}</span>
          </div>
        </div>
      </div>
    </div>

    <!-- Preview error -->
    <div v-if="previewError" data-testid="preview-page-error" class="rounded-xl border border-error/30 bg-error/5 p-4 mb-4">
      <p class="text-sm text-error">{{ previewError }}</p>
      <button
        type="button"
        data-testid="preview-retry-page"
        class="mt-2 min-h-8 px-3 py-1 text-xs font-medium rounded-lg bg-accent text-on-accent hover:bg-accent-hover transition-colors"
        @click="reload"
      >
        Retry
      </button>
    </div>

    <div v-else-if="cancelled" data-testid="preview-cancelled" class="rounded-xl border border-line bg-elevated p-4 mb-4 text-sm text-ink-2">
      Preview cancelled. No further pages will load; the library was not modified.
    </div>

    <div v-else-if="loadingPage" data-testid="preview-page-loading" class="flex items-center gap-2 py-6 text-sm text-ink-2">
      <span class="material-symbols-outlined animate-spin text-accent text-[18px]">progress_activity</span>
      Loading preview page...
    </div>

    <!-- Current page items -->
    <div v-else-if="activePage" data-testid="preview-page">
      <div v-if="activePage.items.length > 0" class="border border-line rounded-xl overflow-hidden max-h-[320px] overflow-y-auto custom-scrollbar bg-surface">
        <div
          v-for="item in activePage.items"
          :key="`${item.collection}-${item.external_id}`"
          data-testid="preview-page-item"
          class="flex items-center gap-3 px-4 py-2.5 border-b border-line last:border-0"
        >
          <span class="px-2 py-0.5 rounded-full text-label-sm font-bold uppercase bg-accent-soft text-accent shrink-0">{{ item.collection }}</span>
          <div class="min-w-0">
            <p class="text-sm font-medium text-ink truncate">{{ item.title }}</p>
            <p v-if="item.subtitle" class="text-xs text-ink-2 truncate">{{ item.subtitle }}</p>
            <p v-if="item.playlist_name" class="text-label-sm text-ink-2 truncate">playlist: {{ item.playlist_name }}</p>
          </div>
        </div>
      </div>
      <p v-else data-testid="preview-page-empty" class="text-sm text-ink-2 py-4">
        No items in this preview for the selected collections.
      </p>

      <div class="flex items-center justify-between gap-3 mt-3">
        <button
          type="button"
          data-testid="preview-previous-page"
          :disabled="!canPreviousPage"
          class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control text-ink-2 hover:bg-elevated hover:text-ink disabled:opacity-40 disabled:cursor-not-allowed transition-colors"
          @click="previousPage"
        >
          Earlier page
        </button>
        <span class="text-xs text-ink-2" data-testid="preview-page-status">
          Page {{ pageIndex + 1 }} · {{ activePage.items.length }} items on this page
        </span>
        <button
          type="button"
          data-testid="preview-next-page"
          :disabled="!canNextPage"
          class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg bg-accent text-on-accent hover:bg-accent-hover disabled:opacity-40 disabled:cursor-not-allowed transition-colors"
          @click="nextPage"
        >
          Later page
        </button>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  cancelMigrationPreview,
  migrationPreflightReason,
  preflightMigration,
  previewMigrationPage
} from '@/api/migration'
import { formatAccountLabel } from '@/composables/useAccountsStatus'
import { getServiceMetadata } from '@/utils/serviceMetadata'
import type {
  Account,
  MigrationCollection,
  MigrationCollectionCount,
  MigrationDestinationCount,
  MigrationOptions,
  MigrationPreflightReport,
  MigrationPreviewDestination,
  MigrationPreviewPage
} from '@/api/types'

const PAGE_SIZE = 50

const props = defineProps<{
  sourceService: string
  sourceAccountId: number | null
  destinations: MigrationPreviewDestination[]
  collections?: string[]
  playlistIds?: string[]
  options: MigrationOptions
  accounts?: Account[]
}>()

const emit = defineEmits<{
  (event: 'preflight', report: MigrationPreflightReport | null, error: string | null, checking?: boolean): void
}>()

const COLLECTION_LABELS: Record<MigrationCollection, string> = {
  tracks: 'Tracks',
  albums: 'Albums',
  artists: 'Artists',
  playlists: 'Playlists'
}

function collectionLabel(collection: MigrationCollection): string {
  return COLLECTION_LABELS[collection] ?? collection
}

const preflight = ref<MigrationPreflightReport | null>(null)
const preflightError = ref<string | null>(null)
const checkingPreflight = ref(false)
const pages = ref<MigrationPreviewPage[]>([])
const pageIndex = ref(0)
const loadingPage = ref(false)
const previewError = ref<string | null>(null)
const cancelled = ref(false)

/** Session token: a reload or a cancel makes stale responses unrepresentable. */
let session = 0
let previewId: string | null = null

const destinationPayload = computed<MigrationPreviewDestination[]>(() =>
  props.destinations.map(destination => ({
    service: destination.service,
    accountId: destination.accountId ?? null
  }))
)

function serviceDisplayName(serviceId: string): string {
  if (!serviceId) return ''
  return getServiceMetadata(serviceId)?.displayName ?? serviceId
}

function resolveAccountLabel(accountId: number | null | undefined): string {
  if (accountId === null || accountId === undefined) return 'default account'
  const account = props.accounts?.find(a => a.id === accountId)
  return account ? formatAccountLabel(account) : 'selected account'
}

const destinationLabel = computed(() =>
  destinationPayload.value.map(destination => serviceDisplayName(destination.service)).join(', ') || 'no destination'
)
const sourceLabel = computed(() => serviceDisplayName(props.sourceService) || 'no source')

/** Reload when the request actually changes; timers and identity do not count. */
const requestSignature = computed(() =>
  JSON.stringify({
    source: props.sourceService,
    sourceAccountId: props.sourceAccountId,
    destinations: destinationPayload.value,
    collections: props.collections ?? [],
    playlistIds: props.playlistIds ?? []
  })
)

const activePage = computed(() => pages.value[pageIndex.value] ?? null)
const firstPage = computed(() => pages.value[0] ?? null)
const sourceCounts = computed<MigrationCollectionCount[]>(() => firstPage.value?.counts ?? [])
const destinationCounts = computed<MigrationDestinationCount[]>(() => firstPage.value?.destinations ?? [])
const blockedReason = computed(() => {
  if (preflightError.value) return preflightError.value
  if (!preflight.value || preflight.value.ready) return null
  const reason = migrationPreflightReason(preflight.value)
  // A not-ready report with no issue would otherwise render as "passed".
  return reason === 'preflight passed' ? 'the preflight reported the migration as not ready' : reason
})

const canPreviousPage = computed(() => pageIndex.value > 0)
const canNextPage = computed(() => {
  if (loadingPage.value || cancelled.value) return false
  if (pageIndex.value + 1 < pages.value.length) return true
  return Boolean(activePage.value?.next_cursor)
})

function errorMessage(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message) return error.message
  if (typeof error === 'string' && error) return error
  return fallback
}

async function checkPreflight(token: number): Promise<void> {
  checkingPreflight.value = true
  try {
    const report = await preflightMigration(
      props.sourceService,
      destinationPayload.value,
      props.options,
      props.sourceAccountId,
      props.collections
    )
    if (token !== session || cancelled.value) return
    preflight.value = report
    preflightError.value = null
    emit('preflight', report, null)
  } catch (error) {
    if (token !== session || cancelled.value) return
    preflight.value = null
    preflightError.value = errorMessage(error, 'The migration preflight could not run.')
    emit('preflight', null, preflightError.value)
  } finally {
    if (token === session) checkingPreflight.value = false
  }
}

async function loadPage(token: number, id: string, cursor: string | null): Promise<void> {
  loadingPage.value = true
  previewError.value = null
  try {
    const page = await previewMigrationPage(
      props.sourceService,
      destinationPayload.value,
      props.playlistIds,
      props.collections,
      props.sourceAccountId,
      cursor,
      PAGE_SIZE,
      id
    )
    // A cancelled preview or a newer request must never repopulate the view.
    if (token !== session || cancelled.value) return
    if (page.cancelled) {
      cancelled.value = true
      return
    }
    pages.value.push(page)
    pageIndex.value = pages.value.length - 1
  } catch (error) {
    if (token !== session || cancelled.value) return
    previewError.value = errorMessage(error, 'The preview page could not load.')
  } finally {
    if (token === session) loadingPage.value = false
  }
}

async function reload(): Promise<void> {
  const token = ++session
  // Unique per load: a stale cancellation token must never poison a new session.
  previewId = `migration-preview-${Date.now()}-${Math.random().toString(36).slice(2)}`
  pages.value = []
  pageIndex.value = 0
  previewError.value = null
  cancelled.value = false
  preflight.value = null
  preflightError.value = null
  checkingPreflight.value = false
  loadingPage.value = false

  if (!props.sourceService || destinationPayload.value.length === 0) {
    emit('preflight', null, null)
    return
  }
  // M-24: the step gate stays closed until the check answers.
  emit('preflight', null, null, true)
  await checkPreflight(token)
  if (token !== session || cancelled.value || !previewId) return
  await loadPage(token, previewId, null)
}

async function nextPage(): Promise<void> {
  if (!canNextPage.value) return
  if (pageIndex.value + 1 < pages.value.length) {
    pageIndex.value += 1
    return
  }
  const cursor = activePage.value?.next_cursor
  if (!cursor || !previewId) return
  await loadPage(session, previewId, cursor)
}

function previousPage(): void {
  if (canPreviousPage.value) pageIndex.value -= 1
}

/** Stop the in-flight page and tell the backend to abandon its session. */
async function cancelPreview(): Promise<void> {
  if (cancelled.value) return
  cancelled.value = true
  loadingPage.value = false
  if (checkingPreflight.value) {
    checkingPreflight.value = false
    emit('preflight', null, 'The preflight check was cancelled. Restart the preview to check again.')
  }
  const id = previewId
  if (!id) return
  try {
    await cancelMigrationPreview(id)
  } catch {
    // Stopping is best effort: the view already ignores any late page.
  }
}

watch(requestSignature, () => {
  void reload()
}, { immediate: true })
</script>

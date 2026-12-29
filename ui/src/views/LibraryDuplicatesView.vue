<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
/**
 * LibraryDuplicatesView.vue — 107b (issue #447): vista de duplicados de la
 * biblioteca.
 *
 * Los clústeres, las propuestas, el diff y la fusión vienen del backend por
 * `ui/src/api/trackDuplicates.ts`; esta vista no llama a `invoke` y no
 * reimplementa la agrupación. Las propuestas (#779) son las filas de una misma
 * grabación según la puerta de identidad: la vista previa dice cuáles se unen
 * y cuál queda, y nada se aplica sin confirmar, en conjunto o por grupo. En
 * los clústeres de clave fuerte la fusión es manual: se elige origen y
 * destino, se revisa el diff, se confirma en un diálogo y solo entonces se
 * llama al comando. «Not duplicates» descarta las parejas del grupo y se deshace
 * desde el registro (#516). Deshacer una fusión pregunta primero al backend si algo cambió después; si hay
 * bloqueos los muestra y no fuerza la restauración.
 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { duplicatesSnapshot, invalidateDuplicatesSnapshot } from '@/composables/libraryTabCaches'
import { formatTrackDuration } from '@/utils/playerTrack'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import BaseModal from '@/components/ui/BaseModal.vue'
import ExplicitBadge from '@/components/ui/ExplicitBadge.vue'
import {
  applyTrackMergeProposals,
  dismissTrackDuplicates,
  getTrackDuplicateClusters,
  getTrackDuplicateDismissals,
  getTrackMergeProposals,
  getTrackDuplicateDiff,
  getTrackMergeUndoBlockers,
  getTrackMerges,
  mergeTrackDuplicates,
  undoTrackDuplicateDismissal,
  undoTrackMerge,
} from '@/api/trackDuplicates'
import type {
  DuplicateCluster,
  DuplicateDismissalGroup,
  DuplicateFieldDiff,
  DuplicateTrack,
  DuplicateTrackAccount,
  DuplicateTrackSource,
  MergeProposal,
  TrackDuplicateDismissal,
  TrackMerge,
} from '@/api/types'
import LibraryTabs from '@/components/LibraryTabs.vue'
import PageHeader from '@/components/ui/PageHeader.vue'
import ScrollRegion from '@/components/ui/ScrollRegion.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import DataTable, { type DataTableColumn } from '@/components/ui/DataTable.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { ICONS } from '@/design/icons'
import LibraryCatalogDedup from '@/components/LibraryCatalogDedup.vue'
import LibraryDataRepair from '@/components/LibraryDataRepair.vue'

defineOptions({ name: 'LibraryDuplicatesView' })

const duplicateTrackColumns: DataTableColumn<DuplicateTrack>[] = [
  { key: 'track', label: 'Track', headerClass: 'px-5 py-2 font-semibold', cellClass: 'px-5 py-3' },
  { key: 'quality', label: 'Quality', headerClass: 'px-3 py-2 font-semibold', cellClass: 'px-3 py-3 text-xs text-ink-2', cellTestid: 'duplicate-track-quality' },
  { key: 'sources', label: 'Sources', headerClass: 'px-3 py-2 font-semibold', cellClass: 'px-3 py-3 text-xs text-ink-2', cellTestid: 'duplicate-track-sources' },
  { key: 'accounts', label: 'Accounts', headerClass: 'px-3 py-2 font-semibold', cellClass: 'px-3 py-3 text-xs text-ink-2', cellTestid: 'duplicate-track-accounts' },
  { key: 'download', label: 'Download', headerClass: 'px-3 py-2 font-semibold', cellClass: 'px-3 py-3 text-xs text-ink-2', cellTestid: 'duplicate-track-download' },
]

const duplicateDiffColumns: DataTableColumn<DuplicateFieldDiff>[] = [
  { key: 'field', label: 'Field', headerClass: 'py-1 pr-3 font-semibold', cellClass: 'py-1 pr-3 font-medium' },
  { key: 'source', label: 'Source', headerClass: 'py-1 pr-3 font-semibold', cellClass: 'py-1 pr-3 break-all' },
  { key: 'target', label: 'Target', headerClass: 'py-1 pr-3 font-semibold', cellClass: 'py-1 pr-3 break-all' },
  { key: 'differs', label: 'Differs', headerClass: 'py-1 font-semibold', cellClass: 'py-1' },
]

const clusters = ref<DuplicateCluster[]>([])
const merges = ref<TrackMerge[]>([])
const proposals = ref<MergeProposal[]>([])
const dismissals = ref<TrackDuplicateDismissal[]>([])
/** Grupos que se están revisando en el diálogo de confirmación. */
const proposalConfirmation = ref<MergeProposal[] | null>(null)
const loading = ref(true)
const error = ref<string | null>(null)
// S-65: si la carga falló, no se afirma «No duplicates» ni «No merges yet».
const loadFailed = ref(false)
const notice = ref<string | null>(null)
const busy = ref(false)

const sourceByCluster = ref<Record<number, number | null>>({})
const targetByCluster = ref<Record<number, number | null>>({})
const diffByCluster = ref<Record<number, DuplicateFieldDiff[]>>({})
const diffLoading = ref<Record<number, boolean>>({})

const mergeConfirmation = ref<{
  clusterId: number
  source: DuplicateTrack
  target: DuplicateTrack
} | null>(null)
const undoConfirmation = ref<TrackMerge | null>(null)
const undoBlockers = ref<Record<number, string[]>>({})

const totalGroups = computed(() => clusters.value.length)

/** Grupos desplegados; todos empiezan plegados para que la lista se lea por grupos. */
const expandedGroups = ref<Set<number>>(new Set())
function isExpanded(clusterId: number): boolean {
  return expandedGroups.value.has(clusterId)
}
function toggleGroup(clusterId: number): void {
  const next = new Set(expandedGroups.value)
  if (next.has(clusterId)) next.delete(clusterId)
  else next.add(clusterId)
  expandedGroups.value = next
}
const totalTracks = computed(() =>
  clusters.value.reduce((sum, cluster) => sum + cluster.tracks.length, 0)
)
const appliedMerges = computed(() => merges.value.filter((merge) => merge.status === 'applied'))

const foldedRows = computed(() => proposalConfirmation.value?.reduce(
  (sum, proposal) => sum + proposal.merge.length, 0
) ?? 0)

const REASON_LABEL: Record<string, string> = {
  identity: 'Same recording',
  same_song: 'Same song, different ISRC',
  isrc: 'ISRC',
  fingerprint: 'Acoustic fingerprint',
  isrc_fingerprint: 'ISRC and acoustic fingerprint',
}
function reasonLabel(reason: string): string {
  return REASON_LABEL[reason] ?? reason
}

/** Las dos reglas de propuesta se guardan como `identity`; la regla va en la evidencia. */
function mergeRule(merge: TrackMerge): string {
  if (merge.reason !== 'identity') return merge.reason
  try {
    const evidence = JSON.parse(merge.evidenceJson) as { rule?: unknown }
    return evidence.rule === 'same_song' ? 'same_song' : 'identity'
  } catch {
    return 'identity'
  }
}

const MERGE_STATUS_LABEL = { applied: 'Applied', undone: 'Undone' } as const

const DOWNLOAD_LABEL: Record<string, string> = {
  not_downloaded: 'Not downloaded',
  queued: 'Queued',
  downloading: 'Downloading',
  downloaded: 'Downloaded',
  completed: 'Downloaded',
  failed: 'Failed',
}
function downloadLabel(status: string): string {
  return DOWNLOAD_LABEL[status] ?? status.replace(/_/g, ' ')
}

/** SQLite guarda UTC sin zona; se muestra en la hora local del usuario. */
function localTime(value: string): string {
  const parsed = new Date(/[zZ]|[+-]\d\d:\d\d$/.test(value) ? value : `${value.replace(' ', 'T')}Z`)
  return Number.isNaN(parsed.getTime())
    ? value
    : parsed.toLocaleString('en-US', { dateStyle: 'medium', timeStyle: 'short' })
}

function mergeSideLabel(id: number, side: TrackMerge['source']): string {
  const named = [side.title, side.artist, side.album].filter(Boolean).join(' · ')
  return named ? `${named} (#${id})` : `track ${id}`
}

function shortFingerprint(value: string): string {
  return value.length > 16 ? `${value.slice(0, 16)}…` : value
}

/** S-66: dentro de un clúster los títulos suelen coincidir. */
function pickerLabel(track: DuplicateTrack): string {
  return [
    track.title,
    track.albumName || 'Unknown album',
    track.audioQuality || 'Unknown quality',
    downloadLabel(track.downloadStatus),
    `#${track.id}`,
  ].join(' · ')
}

// S-70: listas largas por páginas; «Merge all» sigue enseñando todo al confirmar.
const PAGE = 50
const proposalLimit = ref(PAGE)
const clusterLimit = ref(PAGE)
const mergeLimit = ref(PAGE)
const visibleProposals = computed(() => proposals.value.slice(0, proposalLimit.value))
const visibleClusters = computed(() => clusters.value.slice(0, clusterLimit.value))
const visibleMerges = computed(() => merges.value.slice(0, mergeLimit.value))

// S-52: la bandeja de revisiones enlaza a un grupo (?cluster) o propuesta (?proposal).
const route = useRoute()
const targeted = ref<string | null>(null)

async function focusTarget(): Promise<void> {
  const cluster = Number(route?.query?.cluster)
  const proposal = route?.query?.proposal
  let key: string | null = null
  if (cluster) {
    const index = clusters.value.findIndex((entry) => entry.clusterId === cluster)
    if (index < 0) return
    clusterLimit.value = Math.max(clusterLimit.value, index + 1)
    expandedGroups.value = new Set(expandedGroups.value).add(cluster)
    key = `cluster-${cluster}`
  } else if (typeof proposal === 'string') {
    const index = proposals.value.findIndex((entry) => `${entry.rule}-${entry.keep.id}` === proposal)
    if (index < 0) return
    proposalLimit.value = Math.max(proposalLimit.value, index + 1)
    key = `proposal-${proposal}`
  }
  if (!key || key === targeted.value) return
  targeted.value = key
  await nextTick()
  const element = document.querySelector<HTMLElement>(`[data-target="${key}"]`)
  element?.scrollIntoView?.({ block: 'start' })
  element?.focus({ preventScroll: true })
}

watch(() => [route?.query?.cluster, route?.query?.proposal, loading.value, clusters.value], () => {
  if (!loading.value) void focusTarget()
})

function proposalRows(proposal: MergeProposal): DuplicateTrack[] {
  return [proposal.keep, ...proposal.merge]
}

function rowSources(track: DuplicateTrack): string {
  return track.sources.length ? track.sources.map(sourceLabel).join(', ') : 'No source'
}

async function confirmProposals(): Promise<void> {
  const selected = proposalConfirmation.value
  if (!selected || busy.value) return
  busy.value = true
  error.value = null
  notice.value = null
  try {
    const folded = await applyTrackMergeProposals(selected.map((proposal) => ({
      keepTrackId: proposal.keep.id,
      mergeTrackIds: proposal.merge.map((track) => track.id),
    })))
    notice.value = `Merged ${folded} ${folded === 1 ? 'row' : 'rows'}. The audio files were not touched.`
    proposalConfirmation.value = null
    invalidateDuplicatesSnapshot()
    await reload()
  } catch (e) {
    // La lista pudo cambiar bajo la vista previa: se vuelve a leer para que
    // la siguiente confirmación sea sobre lo que hay.
    const message = formatActionError(e)
    proposalConfirmation.value = null
    invalidateDuplicatesSnapshot()
    await reload()
    error.value = message
  } finally {
    busy.value = false
  }
}

function trackById(cluster: DuplicateCluster, trackId: number | null): DuplicateTrack | null {
  return cluster.tracks.find((track) => track.id === trackId) ?? null
}

function sourceTrack(cluster: DuplicateCluster): DuplicateTrack | null {
  return trackById(cluster, sourceByCluster.value[cluster.clusterId] ?? null)
}

function targetTrack(cluster: DuplicateCluster): DuplicateTrack | null {
  return trackById(cluster, targetByCluster.value[cluster.clusterId] ?? null)
}

function selectedPairIsValid(cluster: DuplicateCluster): boolean {
  const source = sourceTrack(cluster)
  const target = targetTrack(cluster)
  return source !== null && target !== null && source.id !== target.id
}

function initializeSelection(cluster: DuplicateCluster): void {
  if (cluster.tracks.length < 2) return
  const ids = cluster.tracks.map((track) => track.id)
  const currentSource = sourceByCluster.value[cluster.clusterId]
  const currentTarget = targetByCluster.value[cluster.clusterId]
  // Tras una fusión o un deshacer los ids elegidos pueden haber dejado el
  // grupo: se cae a las dos primeras pistas vigentes, nunca a un id ausente.
  const source = currentSource !== null && currentSource !== undefined && ids.includes(currentSource)
    ? currentSource
    : ids[0]
  const target = currentTarget !== null && currentTarget !== undefined && ids.includes(currentTarget) && currentTarget !== source
    ? currentTarget
    : ids.find((id) => id !== source) ?? null
  sourceByCluster.value[cluster.clusterId] = source
  targetByCluster.value[cluster.clusterId] = target
}

function setSource(cluster: DuplicateCluster, event: Event): void {
  const value = Number((event.target as HTMLSelectElement).value)
  sourceByCluster.value[cluster.clusterId] = Number.isFinite(value) ? value : null
  delete diffByCluster.value[cluster.clusterId]
}

function setTarget(cluster: DuplicateCluster, event: Event): void {
  const value = Number((event.target as HTMLSelectElement).value)
  targetByCluster.value[cluster.clusterId] = Number.isFinite(value) ? value : null
  delete diffByCluster.value[cluster.clusterId]
}

async function compare(cluster: DuplicateCluster): Promise<void> {
  const source = sourceTrack(cluster)
  const target = targetTrack(cluster)
  if (!source || !target || source.id === target.id) {
    diffByCluster.value[cluster.clusterId] = []
    return
  }
  diffLoading.value[cluster.clusterId] = true
  error.value = null
  try {
    diffByCluster.value[cluster.clusterId] = await getTrackDuplicateDiff(source.id, target.id)
  } catch (e) {
    error.value = formatActionError(e)
    delete diffByCluster.value[cluster.clusterId]
  } finally {
    diffLoading.value[cluster.clusterId] = false
  }
}

function requestMerge(cluster: DuplicateCluster): void {
  const source = sourceTrack(cluster)
  const target = targetTrack(cluster)
  if (!source || !target || source.id === target.id) return
  mergeConfirmation.value = { clusterId: cluster.clusterId, source, target }
}

async function confirmMerge(): Promise<void> {
  const confirmation = mergeConfirmation.value
  if (!confirmation || busy.value) return
  busy.value = true
  error.value = null
  notice.value = null
  try {
    const merge = await mergeTrackDuplicates(confirmation.source.id, confirmation.target.id)
    notice.value = `Merged track ${merge.sourceTrackId} into ${merge.targetTrackId}. The audio files were not touched.`
    mergeConfirmation.value = null
    invalidateDuplicatesSnapshot()
    await reload()
  } catch (e) {
    error.value = formatActionError(e)
  } finally {
    busy.value = false
  }
}

/** Una entrada por clave del clúster, con todas las pistas que la comparten. */
function dismissalGroups(cluster: DuplicateCluster): DuplicateDismissalGroup[] {
  const groups = new Map<string, DuplicateDismissalGroup>()
  for (const key of cluster.keys) {
    const id = `${key.reason}:${key.keyValue}`
    const group = groups.get(id) ?? { trackIds: [], reason: key.reason, keyValue: key.keyValue }
    group.trackIds.push(key.trackId)
    groups.set(id, group)
  }
  return [...groups.values()]
}

async function runDismissalChange(change: () => Promise<string>): Promise<void> {
  if (busy.value) return
  busy.value = true
  error.value = null
  notice.value = null
  let message: string | null = null
  let failure: string | null = null
  try {
    message = await change()
  } catch (e) {
    failure = formatActionError(e)
  }
  invalidateDuplicatesSnapshot()
  await reload()
  notice.value = message
  if (failure) error.value = failure
  busy.value = false
}

function dismissCluster(cluster: DuplicateCluster): Promise<void> {
  return runDismissalChange(async () => {
    await dismissTrackDuplicates(dismissalGroups(cluster))
    return `Marked ${cluster.tracks.length} tracks as not duplicates. You can undo this below.`
  })
}

function undoDismissal(dismissal: TrackDuplicateDismissal): Promise<void> {
  return runDismissalChange(async () => {
    await undoTrackDuplicateDismissal(dismissal.id)
    return 'The pair counts as a duplicate again.'
  })
}

function dismissedTrackLabel(id: number, title: string | null, artist: string | null): string {
  if (title === null) return `Track ${id} (no longer in the library)`
  return artist ? `${title} · ${artist}` : title
}

async function requestUndo(merge: TrackMerge): Promise<void> {
  if (busy.value) return
  busy.value = true
  error.value = null
  notice.value = null
  try {
    const blockers = await getTrackMergeUndoBlockers(merge.id)
    if (blockers.length > 0) {
      undoBlockers.value[merge.id] = blockers
      notice.value = 'This merge cannot be undone: later changes would be overwritten.'
      return
    }
    delete undoBlockers.value[merge.id]
    undoConfirmation.value = merge
  } catch (e) {
    error.value = formatActionError(e)
  } finally {
    busy.value = false
  }
}

async function confirmUndo(): Promise<void> {
  const merge = undoConfirmation.value
  if (!merge || busy.value) return
  busy.value = true
  error.value = null
  notice.value = null
  try {
    await undoTrackMerge(merge.id)
    notice.value = `Merge ${merge.id} undone: the source track is restored.`
    undoConfirmation.value = null
    invalidateDuplicatesSnapshot()
    await reload()
  } catch (e) {
    error.value = formatActionError(e)
  } finally {
    busy.value = false
  }
}

async function reload(options?: { silent?: boolean }): Promise<void> {
  if (!options?.silent) loading.value = true
  error.value = null
  loadFailed.value = false
  try {
    const [nextClusters, nextMerges, nextProposals, nextDismissals] = await Promise.all([
      getTrackDuplicateClusters(),
      getTrackMerges(),
      getTrackMergeProposals(),
      getTrackDuplicateDismissals(),
    ])
    dismissals.value = nextDismissals
    proposals.value = nextProposals
    clusters.value = nextClusters
    merges.value = nextMerges
    duplicatesSnapshot.loaded = true
    duplicatesSnapshot.clusters = nextClusters
    duplicatesSnapshot.merges = nextMerges
    duplicatesSnapshot.proposals = nextProposals
    duplicatesSnapshot.dismissals = nextDismissals
    diffByCluster.value = {}
    for (const cluster of nextClusters) initializeSelection(cluster)
  } catch (e) {
    loadFailed.value = true
    error.value = formatActionError(e)
  } finally {
    loading.value = false
  }
}

function sourceLabel(source: DuplicateTrackSource): string {
  const parts = [source.serviceName]
  if (source.format) parts.push(source.format)
  if (source.bitDepth !== null && source.sampleRate !== null) {
    parts.push(`${source.bitDepth}/${source.sampleRate / 1000}`)
  } else if (source.bitrate !== null) {
    parts.push(`${source.bitrate}kbps`)
  }
  if (!source.available) parts.push(`(${source.availabilityStatus})`)
  return parts.join(' ')
}

function accountLabel(account: DuplicateTrackAccount): string {
  const name = account.displayName || `Account ${account.accountId}`
  const collections = account.collections.length ? `: ${account.collections.join(', ')}` : ''
  return `${name} (${account.serviceName})${collections}`
}

function itemActionCount(merge: TrackMerge, action: string): number {
  return merge.items.filter((item) => item.action === action).length
}

const offLibraryInvalidated = onLibraryPagesInvalidated(() => {
  invalidateDuplicatesSnapshot()
})

onMounted(() => {
  if (duplicatesSnapshot.loaded) {
    clusters.value = duplicatesSnapshot.clusters
    merges.value = duplicatesSnapshot.merges
    proposals.value = duplicatesSnapshot.proposals
    dismissals.value = duplicatesSnapshot.dismissals
    for (const cluster of clusters.value) initializeSelection(cluster)
    loading.value = false
    void reload({ silent: true })
    return
  }
  void reload()
})

onUnmounted(() => {
  offLibraryInvalidated()
})
</script>

<template>
  <div class="h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader :icon="ICONS.nav.library" eyebrow="Collection" title="Duplicates">
        <template #badges>
          <AppBadge tone="accent" data-testid="duplicates-total">{{ totalGroups }} groups</AppBadge>
        </template>
        <template #subtitle>
          <span data-testid="duplicates-summary">
            {{ proposals.length }} proposed merges of the same recording. {{ totalGroups }} groups ·
            {{ totalTracks }} tracks share a canonical ISRC or acoustic fingerprint.
          </span>
        </template>
        <template #actions>
          <LibraryTabs current="duplicates" />
        </template>
      </PageHeader>
    </div>

    <div class="page-body flex-1 min-h-0 overflow-auto space-y-(--density-gutter)" data-testid="library-duplicates-view">
      <div v-if="error" data-testid="duplicates-error">
        <ErrorMessage
          title="Something went wrong with duplicates"
          :message="error"
          :retry-label="loadFailed ? 'Retry' : undefined"
          retry-testid="duplicates-retry"
          @retry="reload()"
        />
      </div>
      <div v-if="notice" data-testid="duplicates-notice">
        <ShellBanner tone="info">{{ notice }}</ShellBanner>
      </div>

      <div v-if="loading" data-testid="duplicates-loading">
        <SkeletonRows :count="6" label="Loading duplicate groups…" />
      </div>

      <div v-else-if="!loadFailed && !clusters.length && !proposals.length" data-testid="duplicates-empty">
        <EmptyState
          :icon="ICONS.status.ready"
          title="No duplicates"
          hint="No two live tracks share an ISRC or an acoustic fingerprint, and no rows look like the same recording."
        />
      </div>

      <section
        v-if="proposals.length"
        class="rounded-xl border border-line bg-surface"
        data-testid="merge-proposals"
      >
        <header class="flex flex-wrap items-center justify-between gap-3 px-5 py-4 border-b border-line">
          <div>
            <h2 class="text-base font-semibold text-ink">Same recording, separate rows</h2>
            <p class="text-xs text-ink-2">
              Same title and artist, length within 5 seconds, and at least one row without ISRC; or
              the same song with a different ISRC (length within 2 seconds, not Live, Remix or
              Acoustic), which may be another mix, so check each one. Nothing changes until you confirm.
            </p>
          </div>
          <button
            type="button"
            class="btn btn--primary btn--compact target-min text-xs font-semibold"
            data-testid="merge-proposals-all"
            :disabled="busy || loading"
            @click="proposalConfirmation = proposals"
          >Merge all {{ proposals.length }}…</button>
        </header>
        <ul class="divide-y divide-line">
          <li
            v-for="proposal in visibleProposals"
            :key="`${proposal.rule}-${proposal.keep.id}`"
            :data-target="`proposal-${proposal.rule}-${proposal.keep.id}`"
            :aria-current="targeted === `proposal-${proposal.rule}-${proposal.keep.id}` ? 'true' : undefined"
            tabindex="-1"
            class="flex flex-wrap items-start justify-between gap-3 px-5 py-3"
            data-testid="merge-proposal"
          >
            <ul class="space-y-1">
              <li
                v-for="track in proposalRows(proposal)"
                :key="track.id"
                class="text-xs text-ink-2"
                data-testid="merge-proposal-row"
              >
                <span class="font-semibold text-ink">{{ track.id === proposal.keep.id ? 'Stays' : 'Merges in' }}:
                  {{ track.title }}</span>
                <ExplicitBadge :explicit="track.explicit" class="ml-1" />
                <AppBadge
                  v-if="proposal.rule === 'same_song' && track.id === proposal.keep.id"
                  tone="warn"
                  class="ml-1"
                  data-testid="merge-proposal-rule"
                >Same song, different ISRC: check it is not another mix</AppBadge>
                · {{ track.artistName || 'Unknown artist' }} · {{ track.albumName || 'Unknown album' }}
                · {{ formatTrackDuration(track.durationMs, { rounding: 'round', showHours: false }) }} · {{ track.isrc ? `ISRC ${track.isrc}` : 'no ISRC' }}
                · {{ rowSources(track) }}
              </li>
            </ul>
            <button
              type="button"
              class="btn btn--secondary btn--compact target-min text-xs font-semibold"
              data-testid="merge-proposal-one"
              :disabled="busy || loading"
              @click="proposalConfirmation = [proposal]"
            >Merge this group…</button>
          </li>
        </ul>
        <div v-if="proposals.length > visibleProposals.length" class="px-5 py-3 border-t border-line">
          <button
            type="button"
            class="btn btn--secondary btn--compact target-min text-xs font-semibold"
            data-testid="merge-proposals-more"
            @click="proposalLimit += PAGE"
          >Show more ({{ visibleProposals.length }} of {{ proposals.length }})</button>
        </div>
      </section>

      <LibraryCatalogDedup />
      <LibraryDataRepair />

      <section
        v-for="cluster in visibleClusters"
        :key="cluster.clusterId"
        :data-target="`cluster-${cluster.clusterId}`"
        :aria-current="targeted === `cluster-${cluster.clusterId}` ? 'true' : undefined"
        tabindex="-1"
        class="rounded-xl border border-line bg-surface"
        data-testid="duplicate-group"
        :data-cluster-id="cluster.clusterId"
      >
        <header class="flex flex-wrap items-center gap-2 px-5 py-4" :class="{ 'border-b border-line': isExpanded(cluster.clusterId) }">
          <!-- Decisión 2 del usuario (22 dic): se cuenta por grupos y cada grupo
               se despliega por separado para ver sus pistas. -->
          <button
            type="button"
            class="flex items-center gap-2 text-left target-min rounded focus-visible:focus-ring"
            data-testid="duplicate-group-toggle"
            :aria-expanded="isExpanded(cluster.clusterId)"
            :aria-controls="`duplicate-group-body-${cluster.clusterId}`"
            @click="toggleGroup(cluster.clusterId)"
          >
            <span class="material-symbols-outlined text-base text-ink-2" aria-hidden="true">{{ isExpanded(cluster.clusterId) ? 'expand_less' : 'expand_more' }}</span>
            <h2 class="text-base font-semibold text-ink">
              {{ cluster.tracks[0]?.title ?? `Group ${cluster.clusterId}` }} · {{ cluster.tracks.length }} tracks
            </h2>
          </button>
          <AppBadge
            v-for="reason in cluster.reasons"
            :key="reason"
            tone="accent"
            data-testid="duplicate-reason"
            :data-reason="reason"
          >{{ reasonLabel(reason) }}</AppBadge>
        </header>
        <div v-show="isExpanded(cluster.clusterId)" :id="`duplicate-group-body-${cluster.clusterId}`" data-testid="duplicate-group-body">

        <div class="px-5 py-3 border-b border-line">
          <span class="text-xs font-semibold uppercase tracking-wide text-ink-2">Shared keys</span>
          <ul class="mt-1 space-y-1">
            <li
              v-for="key in cluster.keys"
              :key="`${key.trackId}-${key.reason}-${key.keyValue}`"
              class="text-xs text-ink-2"
              data-testid="duplicate-key"
            >
              {{ reasonLabel(key.reason) }} · track {{ key.trackId }} ·
              <code class="break-all" :title="key.keyValue">{{ shortFingerprint(key.keyValue) }}</code>
            </li>
          </ul>
        </div>

        <ScrollRegion label="Duplicate tracks comparison table" class="overflow-x-auto">
          <DataTable
            class="text-sm"
            :caption="`Duplicate tracks in cluster ${cluster.clusterId}`"
            :columns="duplicateTrackColumns"
            :rows="cluster.tracks"
            :row-key="(track) => track.id"
            thead-class="text-left text-xs uppercase tracking-wide text-ink-2"
            row-class="border-t border-line align-top"
            :row-attrs="(track) => ({ 'data-testid': 'duplicate-track', 'data-track-id': track.id })"
          >
            <template #cell-track="{ row: track }">
              <div class="font-semibold text-ink flex items-center gap-1 min-w-0">
                <span class="truncate">{{ track.title }}</span>
                <ExplicitBadge :explicit="track.explicit" />
              </div>
              <div class="text-xs text-ink-2">
                {{ track.artistName || 'Unknown artist' }} · {{ track.albumName || 'Unknown album' }}
                · {{ formatTrackDuration(track.durationMs, { rounding: 'round', showHours: false }) }}
              </div>
              <div class="mt-1 text-xs text-ink-2">
                <span v-if="track.isrc">ISRC {{ track.isrc }}</span>
                <span v-if="track.acoustidFingerprint" class="ml-2 break-all" :title="track.acoustidFingerprint">Fingerprint {{ shortFingerprint(track.acoustidFingerprint) }}</span>
              </div>
            </template>
            <template #cell-quality="{ row: track }">
              {{ track.audioQuality || 'Unknown quality' }}
              <div v-if="track.downloadQuality">{{ track.downloadQuality }}</div>
            </template>
            <template #cell-sources="{ row: track }">
              <div v-if="!track.sources.length">No source</div>
              <div v-for="source in track.sources" :key="`${track.id}-${source.serviceId}`" data-testid="duplicate-source">
                {{ sourceLabel(source) }}
              </div>
            </template>
            <template #cell-accounts="{ row: track }">
              <div v-if="!track.accounts.length">No account</div>
              <div v-for="account in track.accounts" :key="`${track.id}-${account.accountId}`" data-testid="duplicate-account">
                {{ accountLabel(account) }}
              </div>
            </template>
            <template #cell-download="{ row: track }">
              {{ downloadLabel(track.downloadStatus) }}
            </template>
          </DataTable>
        </ScrollRegion>

        <div class="px-5 py-4 border-t border-line space-y-3">
          <div class="flex flex-wrap items-center gap-2">
            <label class="text-xs font-semibold text-ink-2" :for="`source-${cluster.clusterId}`">Merge source</label>
            <select
              :id="`source-${cluster.clusterId}`"
              class="filter-field target-min text-sm"
              data-testid="duplicate-source-select"
              :value="sourceByCluster[cluster.clusterId] ?? ''"
              @change="setSource(cluster, $event)"
            >
              <option v-for="track in cluster.tracks" :key="`source-${track.id}`" :value="track.id">
                {{ pickerLabel(track) }}
              </option>
            </select>
            <span class="text-xs text-ink-2">into</span>
            <select
              :aria-label="`Target track to merge into for cluster ${cluster.clusterId}`"
              class="filter-field target-min text-sm"
              data-testid="duplicate-target-select"
              :value="targetByCluster[cluster.clusterId] ?? ''"
              @change="setTarget(cluster, $event)"
            >
              <option v-for="track in cluster.tracks" :key="`target-${track.id}`" :value="track.id">
                {{ pickerLabel(track) }}
              </option>
            </select>
            <button
              type="button"
              class="btn btn--secondary btn--compact target-min text-xs font-semibold"
              data-testid="duplicate-compare"
              :disabled="!selectedPairIsValid(cluster) || diffLoading[cluster.clusterId] === true"
              @click="compare(cluster)"
            >{{ diffLoading[cluster.clusterId] ? 'Loading diff…' : 'Compare fields' }}</button>
            <button
              type="button"
              class="btn btn--primary btn--compact target-min text-xs font-semibold"
              data-testid="duplicate-merge-request"
              :disabled="busy || !selectedPairIsValid(cluster)"
              @click="requestMerge(cluster)"
            >Merge manually…</button>
            <button
              type="button"
              class="btn btn--secondary btn--compact target-min text-xs font-semibold"
              data-testid="duplicate-dismiss"
              :disabled="busy || loading"
              @click="dismissCluster(cluster)"
            >Not duplicates</button>
          </div>

          <div v-if="diffByCluster[cluster.clusterId]" data-testid="duplicate-diff">
            <DataTable
              class="text-xs"
              :caption="`Field differences for cluster ${cluster.clusterId}`"
              :columns="duplicateDiffColumns"
              :rows="diffByCluster[cluster.clusterId]"
              :row-key="(row) => row.field"
              thead-class="text-left uppercase tracking-wide text-ink-2"
              :row-class="(row) => (row.differs ? 'text-warn font-medium' : 'text-ink-2')"
              :row-attrs="(row) => ({ 'data-testid': 'duplicate-diff-row', 'data-diff-field': row.field, 'data-differs': row.differs })"
            >
              <template #cell-field="{ row }">{{ row.label }}</template>
              <template #cell-source="{ row }">{{ row.sourceValue ?? '—' }}</template>
              <template #cell-target="{ row }">{{ row.targetValue ?? '—' }}</template>
              <template #cell-differs="{ row }">{{ row.differs ? 'Yes' : 'No' }}</template>
            </DataTable>
          </div>
        </div>
        </div>
      </section>

      <div v-if="clusters.length > visibleClusters.length">
        <button
          type="button"
          class="btn btn--secondary btn--compact target-min text-xs font-semibold"
          data-testid="duplicate-groups-more"
          @click="clusterLimit += PAGE"
        >Show more ({{ visibleClusters.length }} of {{ clusters.length }})</button>
      </div>

      <section
        class="rounded-xl border border-line bg-surface"
        data-testid="duplicate-merge-history"
      >
        <header class="px-5 py-4 border-b border-line">
          <h2 class="text-base font-semibold text-ink">Merge record</h2>
          <p class="text-xs text-ink-2">
            {{ merges.length }} merges · {{ appliedMerges.length }} applied. Undo is all or nothing and
            never overwrites later changes.
          </p>
        </header>
        <div v-if="!merges.length && !loadFailed" class="px-5 py-4 text-sm text-ink-2" data-testid="duplicate-merge-empty">
          No merges yet.
        </div>
        <ul v-else class="divide-y divide-line">
          <li
            v-for="merge in visibleMerges"
            :key="merge.id"
            class="px-5 py-4 space-y-2"
            data-testid="duplicate-merge"
            :data-merge-id="merge.id"
            :data-merge-status="merge.status"
          >
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-semibold text-ink">#{{ merge.id }}</span>
              <span class="text-sm text-ink-2 break-words min-w-0" data-testid="duplicate-merge-sides">
                {{ mergeSideLabel(merge.sourceTrackId, merge.source) }} →
                {{ mergeSideLabel(merge.targetTrackId, merge.target) }}
              </span>
              <AppBadge tone="neutral">
                {{ MERGE_STATUS_LABEL[merge.status] }}
              </AppBadge>
              <span class="text-xs text-ink-2">{{ reasonLabel(mergeRule(merge)) }}</span>
            </div>
            <div class="text-xs text-ink-2" data-testid="duplicate-merge-items">
              moved {{ itemActionCount(merge, 'moved') }} · absorbed {{ itemActionCount(merge, 'absorbed') }} ·
              kept {{ itemActionCount(merge, 'kept') }} · {{ localTime(merge.createdAt) }}
            </div>
            <div v-if="merge.status === 'applied'" class="flex flex-wrap items-center gap-2">
              <button
                type="button"
                class="btn btn--secondary btn--compact target-min text-xs font-semibold"
                data-testid="duplicate-undo-request"
                :disabled="busy"
                @click="requestUndo(merge)"
              >Undo merge…</button>
              <span class="text-xs text-ink-2">Checks first whether anything changed after the merge.</span>
            </div>
            <div
              v-if="merge.status === 'applied' && undoBlockers[merge.id]?.length"
              data-testid="duplicate-undo-blockers"
            >
              <ShellBanner tone="warn" title="Undo blocked; nothing was restored:">
                <ul class="list-disc pl-4">
                  <li v-for="blocker in undoBlockers[merge.id]" :key="blocker">{{ blocker }}</li>
                </ul>
              </ShellBanner>
            </div>
          </li>
        </ul>
        <div v-if="merges.length > visibleMerges.length" class="px-5 py-3 border-t border-line">
          <button
            type="button"
            class="btn btn--secondary btn--compact target-min text-xs font-semibold"
            data-testid="duplicate-merges-more"
            @click="mergeLimit += PAGE"
          >Show more ({{ visibleMerges.length }} of {{ merges.length }})</button>
        </div>
        <div v-if="dismissals.length" class="border-t border-line" data-testid="duplicate-dismissals">
          <h3 class="px-5 pt-4 text-sm font-semibold text-ink">Marked as not duplicates</h3>
          <ul class="divide-y divide-line">
            <li
              v-for="dismissal in dismissals"
              :key="dismissal.id"
              class="flex flex-wrap items-center justify-between gap-3 px-5 py-3"
              data-testid="duplicate-dismissal"
              :data-dismissal-id="dismissal.id"
            >
              <div class="text-xs text-ink-2">
                {{ dismissedTrackLabel(dismissal.trackId, dismissal.trackTitle, dismissal.trackArtist) }}
                ↔ {{ dismissedTrackLabel(dismissal.linkedTrackId, dismissal.linkedTrackTitle, dismissal.linkedTrackArtist) }}
                · {{ reasonLabel(dismissal.reason) }} · {{ localTime(dismissal.createdAt) }}
              </div>
              <button
                type="button"
                class="btn btn--secondary btn--compact target-min text-xs font-semibold"
                data-testid="duplicate-dismissal-undo"
                :disabled="busy"
                @click="undoDismissal(dismissal)"
              >Undo</button>
            </li>
          </ul>
        </div>
      </section>
    </div>

    <BaseModal
      :open="!!proposalConfirmation"
      :title="`Merge ${foldedRows} ${foldedRows === 1 ? 'row' : 'rows'}?`"
      role="alertdialog"
      size="lg"
      :persistent="busy"
      static-backdrop
      data-testid="merge-proposals-confirm"
      @close="proposalConfirmation = null"
    >
      <div class="space-y-4">
        <ul class="space-y-3 text-xs text-ink-2">
          <li v-for="proposal in proposalConfirmation ?? []" :key="`${proposal.rule}-${proposal.keep.id}`" data-testid="merge-proposals-confirm-group">
            <div class="font-semibold text-ink">
              Stays: {{ proposal.keep.title }} (track {{ proposal.keep.id }},
              {{ proposal.keep.albumName || 'Unknown album' }})
            </div>
            <div v-for="track in proposal.merge" :key="track.id">
              Merges in: {{ track.title }} (track {{ track.id }}, {{ track.albumName || 'Unknown album' }})
            </div>
          </li>
        </ul>
        <p class="form-hint">
          Sources, favorites, accounts, playlists, plays, downloads and lyrics end up on the row that
          stays. Audio files are never deleted. All the listed groups are merged together or not at all,
          and each merge can be undone from the merge record.
        </p>
      </div>
      <template #footer>
        <button
          type="button"
          class="btn btn--secondary"
          data-testid="merge-proposals-cancel"
          :disabled="busy"
          @click="proposalConfirmation = null"
        >Cancel</button>
        <button
          type="button"
          class="btn btn--primary"
          data-testid="merge-proposals-confirm-button"
          :disabled="busy"
          @click="confirmProposals"
        >{{ busy ? 'Merging…' : 'Confirm merge' }}</button>
      </template>
    </BaseModal>

    <BaseModal
      :open="!!mergeConfirmation"
      title="Confirm manual merge"
      role="alertdialog"
      :persistent="busy"
      static-backdrop
      data-testid="duplicate-merge-confirm"
      @close="mergeConfirmation = null"
    >
      <div v-if="mergeConfirmation" class="space-y-3">
        <p class="text-sm text-ink-2">
          Fold <strong>{{ mergeConfirmation.source.title }}</strong> (track
          {{ mergeConfirmation.source.id }}) into <strong>{{ mergeConfirmation.target.title }}</strong>
          (track {{ mergeConfirmation.target.id }})?
        </p>
        <p class="form-hint">
          Sources, favorites, accounts, playlists, plays, downloads and lyrics end up on the target;
          conflicting rows are kept in the merge record. Audio files are never deleted. This can be
          undone while nothing else changes.
        </p>
      </div>
      <template #footer>
        <button
          type="button"
          class="btn btn--secondary"
          data-testid="duplicate-merge-cancel"
          @click="mergeConfirmation = null"
        >Cancel</button>
        <button
          type="button"
          class="btn btn--primary"
          data-testid="duplicate-merge-confirm-button"
          :disabled="busy"
          @click="confirmMerge"
        >{{ busy ? 'Merging…' : 'Confirm merge' }}</button>
      </template>
    </BaseModal>

    <BaseModal
      :open="!!undoConfirmation"
      title="Confirm undo"
      role="alertdialog"
      :persistent="busy"
      data-testid="duplicate-undo-confirm"
      static-backdrop
      @close="undoConfirmation = null"
    >
      <div v-if="undoConfirmation" class="space-y-3">
        <p class="text-sm text-ink-2">
          Restore track {{ undoConfirmation.sourceTrackId }} from merge #{{ undoConfirmation.id }}?
        </p>
        <p class="form-hint">
          Every row moved by the merge returns to the source and every absorbed row is reinserted with its
          id. Nothing is forced: if something changed after the merge, the undo is rejected.
        </p>
      </div>
      <template #footer>
        <button
          type="button"
          class="btn btn--secondary"
          data-testid="duplicate-undo-cancel"
          @click="undoConfirmation = null"
        >Cancel</button>
        <button
          type="button"
          class="btn btn--primary"
          data-testid="duplicate-undo-confirm-button"
          :disabled="busy"
          @click="confirmUndo"
        >{{ busy ? 'Restoring…' : 'Confirm undo' }}</button>
      </template>
    </BaseModal>
  </div>
</template>

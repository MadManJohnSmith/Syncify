<script setup lang="ts">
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
 * llama al comando. Deshacer pregunta primero al backend si algo cambió después; si hay
 * bloqueos los muestra y no fuerza la restauración.
 */
import { computed, onMounted, ref } from 'vue'
import {
  applyTrackMergeProposals,
  getTrackDuplicateClusters,
  getTrackMergeProposals,
  getTrackDuplicateDiff,
  getTrackMergeUndoBlockers,
  getTrackMerges,
  mergeTrackDuplicates,
  undoTrackMerge,
} from '@/api/trackDuplicates'
import type {
  DuplicateCluster,
  DuplicateFieldDiff,
  DuplicateTrack,
  DuplicateTrackAccount,
  DuplicateTrackSource,
  MergeProposal,
  TrackMerge,
} from '@/api/types'
import LibraryTabs from '@/components/LibraryTabs.vue'
import PageHeader from '@/components/ui/PageHeader.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { ICONS } from '@/design/icons'
import LibraryCatalogDedup from '@/components/LibraryCatalogDedup.vue'

defineOptions({ name: 'LibraryDuplicatesView' })

const clusters = ref<DuplicateCluster[]>([])
const merges = ref<TrackMerge[]>([])
const proposals = ref<MergeProposal[]>([])
/** Grupos que se están revisando en el diálogo de confirmación. */
const proposalConfirmation = ref<MergeProposal[] | null>(null)
const loading = ref(true)
const error = ref<string | null>(null)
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
const totalTracks = computed(() =>
  clusters.value.reduce((sum, cluster) => sum + cluster.tracks.length, 0)
)
const appliedMerges = computed(() => merges.value.filter((merge) => merge.status === 'applied'))

const foldedRows = computed(() => proposalConfirmation.value?.reduce(
  (sum, proposal) => sum + proposal.merge.length, 0
) ?? 0)

function reasonLabel(reason: string): string {
  if (reason === 'identity') return 'Same recording'
  return reason === 'fingerprint' ? 'Acoustic fingerprint' : 'ISRC'
}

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
    await reload()
  } catch (e) {
    // La lista pudo cambiar bajo la vista previa: se vuelve a leer para que
    // la siguiente confirmación sea sobre lo que hay.
    const message = e instanceof Error ? e.message : String(e)
    proposalConfirmation.value = null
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
    error.value = e instanceof Error ? e.message : String(e)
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
    await reload()
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    busy.value = false
  }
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
    error.value = e instanceof Error ? e.message : String(e)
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
    await reload()
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    busy.value = false
  }
}

async function reload(): Promise<void> {
  loading.value = true
  error.value = null
  try {
    const [nextClusters, nextMerges, nextProposals] = await Promise.all([
      getTrackDuplicateClusters(),
      getTrackMerges(),
      getTrackMergeProposals(),
    ])
    proposals.value = nextProposals
    clusters.value = nextClusters
    merges.value = nextMerges
    diffByCluster.value = {}
    for (const cluster of nextClusters) initializeSelection(cluster)
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    loading.value = false
  }
}

function formatDuration(durationMs: number | null): string {
  if (durationMs === null) return '—'
  const totalSeconds = Math.round(durationMs / 1000)
  const minutes = Math.floor(totalSeconds / 60)
  const seconds = totalSeconds % 60
  return `${minutes}:${String(seconds).padStart(2, '0')}`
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

onMounted(() => {
  void reload()
})
</script>

<template>
  <div class="h-full flex flex-col bg-background-light dark:bg-background-dark overflow-hidden">
    <div class="flex-1 overflow-auto px-8 py-6 space-y-6" data-testid="library-duplicates-view">
      <PageHeader :icon="ICONS.nav.library" eyebrow="Library" title="Duplicates">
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
          <LibraryTabs current="duplicates" variant="band" />
        </template>
      </PageHeader>

      <div v-if="error" data-testid="duplicates-error">
        <ErrorMessage title="Something went wrong with duplicates" :message="error" />
      </div>
      <div v-if="notice" class="rounded-lg border border-blue-300 bg-blue-50 px-4 py-3 text-sm text-blue-700" data-testid="duplicates-notice">
        {{ notice }}
      </div>

      <div v-if="loading" data-testid="duplicates-loading">
        <SkeletonRows :count="6" label="Loading duplicate groups…" />
      </div>

      <div v-else-if="!clusters.length && !proposals.length" data-testid="duplicates-empty">
        <EmptyState
          :icon="ICONS.status.ready"
          title="No duplicates"
          hint="No two live tracks share an ISRC or an acoustic fingerprint, and no rows look like the same recording."
        />
      </div>

      <section
        v-if="proposals.length"
        class="rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark"
        data-testid="merge-proposals"
      >
        <header class="flex flex-wrap items-center justify-between gap-3 px-5 py-4 border-b border-gray-100 dark:border-border-dark/50">
          <div>
            <h2 class="text-base font-semibold text-ink">Same recording, separate rows</h2>
            <p class="text-xs text-text-secondary">
              Same title and artist, length within 5 seconds, and at least one row without ISRC; or
              the same song with a different ISRC (length within 2 seconds, not Live, Remix or
              Acoustic), which may be another mix, so check each one. Nothing changes until you confirm.
            </p>
          </div>
          <button
            type="button"
            class="rounded-lg bg-primary px-3 py-1.5 text-xs font-semibold text-on-accent disabled:opacity-50"
            data-testid="merge-proposals-all"
            :disabled="busy || loading"
            @click="proposalConfirmation = proposals"
          >Merge all {{ proposals.length }}…</button>
        </header>
        <ul class="divide-y divide-gray-100 dark:divide-border-dark/40">
          <li
            v-for="proposal in proposals"
            :key="proposal.keep.id"
            class="flex flex-wrap items-start justify-between gap-3 px-5 py-3"
            data-testid="merge-proposal"
          >
            <ul class="space-y-1">
              <li
                v-for="track in proposalRows(proposal)"
                :key="track.id"
                class="text-xs text-text-secondary"
                data-testid="merge-proposal-row"
              >
                <span class="font-semibold text-ink">{{ track.id === proposal.keep.id ? 'Stays' : 'Merges in' }}:
                  {{ track.title }}</span>
                <span
                  v-if="proposal.rule === 'same_song' && track.id === proposal.keep.id"
                  class="ml-1 rounded-full bg-amber-100 px-2 py-0.5 text-[11px] font-semibold text-amber-800"
                  data-testid="merge-proposal-rule"
                >Same song, different ISRC: check it is not another mix</span>
                · {{ track.artistName || 'Unknown artist' }} · {{ track.albumName || 'Unknown album' }}
                · {{ formatDuration(track.durationMs) }} · {{ track.isrc ? `ISRC ${track.isrc}` : 'no ISRC' }}
                · {{ rowSources(track) }}
              </li>
            </ul>
            <button
              type="button"
              class="rounded-lg border border-gray-300 dark:border-border-dark px-3 py-1.5 text-xs font-semibold text-ink disabled:opacity-50"
              data-testid="merge-proposal-one"
              :disabled="busy || loading"
              @click="proposalConfirmation = [proposal]"
            >Merge this group…</button>
          </li>
        </ul>
      </section>

      <LibraryCatalogDedup />

      <section
        v-for="cluster in clusters"
        :key="cluster.clusterId"
        class="rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark"
        data-testid="duplicate-group"
        :data-cluster-id="cluster.clusterId"
      >
        <header class="flex flex-wrap items-center gap-2 px-5 py-4 border-b border-gray-100 dark:border-border-dark/50">
          <h2 class="text-base font-semibold text-ink">
            Group {{ cluster.clusterId }} · {{ cluster.tracks.length }} tracks
          </h2>
          <span
            v-for="reason in cluster.reasons"
            :key="reason"
            class="rounded-full bg-primary/10 px-2 py-0.5 text-xs font-semibold text-primary"
            data-testid="duplicate-reason"
            :data-reason="reason"
          >{{ reasonLabel(reason) }}</span>
        </header>

        <div class="px-5 py-3 border-b border-gray-100 dark:border-border-dark/50">
          <span class="text-xs font-semibold uppercase tracking-wide text-text-secondary">Shared keys</span>
          <ul class="mt-1 space-y-0.5">
            <li
              v-for="key in cluster.keys"
              :key="`${key.trackId}-${key.reason}-${key.keyValue}`"
              class="text-xs text-text-secondary"
              data-testid="duplicate-key"
            >
              {{ reasonLabel(key.reason) }} · track {{ key.trackId }} · <code>{{ key.keyValue }}</code>
            </li>
          </ul>
        </div>

        <div class="overflow-x-auto">
          <table class="w-full text-sm">
            <thead class="text-left text-xs uppercase tracking-wide text-text-secondary">
              <tr>
                <th class="px-5 py-2 font-semibold">Track</th>
                <th class="px-3 py-2 font-semibold">Quality</th>
                <th class="px-3 py-2 font-semibold">Sources</th>
                <th class="px-3 py-2 font-semibold">Accounts</th>
                <th class="px-3 py-2 font-semibold">Download</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="track in cluster.tracks"
                :key="track.id"
                data-testid="duplicate-track"
                :data-track-id="track.id"
                class="border-t border-gray-100 dark:border-border-dark/40 align-top"
              >
                <td class="px-5 py-3">
                  <div class="font-semibold text-ink">{{ track.title }}</div>
                  <div class="text-xs text-text-secondary">
                    {{ track.artistName || 'Unknown artist' }} · {{ track.albumName || 'Unknown album' }}
                    · {{ formatDuration(track.durationMs) }}
                  </div>
                  <div class="mt-1 text-xs text-text-secondary">
                    <span v-if="track.isrc">ISRC {{ track.isrc }}</span>
                    <span v-if="track.acoustidFingerprint" class="ml-2">Fingerprint {{ track.acoustidFingerprint }}</span>
                  </div>
                </td>
                <td class="px-3 py-3 text-xs text-text-secondary" data-testid="duplicate-track-quality">
                  {{ track.audioQuality || 'Unknown quality' }}
                  <div v-if="track.downloadQuality">{{ track.downloadQuality }}</div>
                </td>
                <td class="px-3 py-3 text-xs text-text-secondary" data-testid="duplicate-track-sources">
                  <div v-if="!track.sources.length">No source</div>
                  <div v-for="source in track.sources" :key="`${track.id}-${source.serviceId}`" data-testid="duplicate-source">
                    {{ sourceLabel(source) }}
                  </div>
                </td>
                <td class="px-3 py-3 text-xs text-text-secondary" data-testid="duplicate-track-accounts">
                  <div v-if="!track.accounts.length">No account</div>
                  <div v-for="account in track.accounts" :key="`${track.id}-${account.accountId}`" data-testid="duplicate-account">
                    {{ accountLabel(account) }}
                  </div>
                </td>
                <td class="px-3 py-3 text-xs text-text-secondary" data-testid="duplicate-track-download">
                  {{ track.downloadStatus }}
                </td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="px-5 py-4 border-t border-gray-100 dark:border-border-dark/50 space-y-3">
          <div class="flex flex-wrap items-center gap-2">
            <label class="text-xs font-semibold text-text-secondary" :for="`source-${cluster.clusterId}`">Merge source</label>
            <select
              :id="`source-${cluster.clusterId}`"
              class="rounded border border-gray-300 dark:border-border-dark bg-transparent px-2 py-1 text-sm"
              data-testid="duplicate-source-select"
              :value="sourceByCluster[cluster.clusterId] ?? ''"
              @change="setSource(cluster, $event)"
            >
              <option v-for="track in cluster.tracks" :key="`source-${track.id}`" :value="track.id">
                {{ track.title }}
              </option>
            </select>
            <span class="text-xs text-text-secondary">into</span>
            <select
              class="rounded border border-gray-300 dark:border-border-dark bg-transparent px-2 py-1 text-sm"
              data-testid="duplicate-target-select"
              :value="targetByCluster[cluster.clusterId] ?? ''"
              @change="setTarget(cluster, $event)"
            >
              <option v-for="track in cluster.tracks" :key="`target-${track.id}`" :value="track.id">
                {{ track.title }}
              </option>
            </select>
            <button
              type="button"
              class="rounded-lg border border-gray-300 dark:border-border-dark px-3 py-1.5 text-xs font-semibold text-ink disabled:opacity-50"
              data-testid="duplicate-compare"
              :disabled="!selectedPairIsValid(cluster) || diffLoading[cluster.clusterId] === true"
              @click="compare(cluster)"
            >{{ diffLoading[cluster.clusterId] ? 'Loading diff…' : 'Compare fields' }}</button>
            <button
              type="button"
              class="rounded-lg bg-primary px-3 py-1.5 text-xs font-semibold text-on-accent disabled:opacity-50"
              data-testid="duplicate-merge-request"
              :disabled="busy || !selectedPairIsValid(cluster)"
              @click="requestMerge(cluster)"
            >Merge manually…</button>
          </div>

          <div v-if="diffByCluster[cluster.clusterId]" data-testid="duplicate-diff">
            <table class="w-full text-xs">
              <thead class="text-left uppercase tracking-wide text-text-secondary">
                <tr>
                  <th class="py-1 pr-3 font-semibold">Field</th>
                  <th class="py-1 pr-3 font-semibold">Source</th>
                  <th class="py-1 pr-3 font-semibold">Target</th>
                  <th class="py-1 font-semibold">Differs</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="row in diffByCluster[cluster.clusterId]"
                  :key="row.field"
                  data-testid="duplicate-diff-row"
                  :data-diff-field="row.field"
                  :data-differs="row.differs"
                  :class="row.differs ? 'text-amber-700 dark:text-amber-400' : 'text-text-secondary'"
                >
                  <td class="py-1 pr-3 font-medium">{{ row.label }}</td>
                  <td class="py-1 pr-3">{{ row.sourceValue ?? '—' }}</td>
                  <td class="py-1 pr-3">{{ row.targetValue ?? '—' }}</td>
                  <td class="py-1">{{ row.differs ? 'Yes' : 'No' }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </div>
      </section>

      <section
        class="rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark"
        data-testid="duplicate-merge-history"
      >
        <header class="px-5 py-4 border-b border-gray-100 dark:border-border-dark/50">
          <h2 class="text-base font-semibold text-ink">Merge record</h2>
          <p class="text-xs text-text-secondary">
            {{ merges.length }} merges · {{ appliedMerges.length }} applied. Undo is all or nothing and
            never overwrites later changes.
          </p>
        </header>
        <div v-if="!merges.length" class="px-5 py-4 text-sm text-text-secondary" data-testid="duplicate-merge-empty">
          No merges yet.
        </div>
        <ul v-else class="divide-y divide-gray-100 dark:divide-border-dark/40">
          <li
            v-for="merge in merges"
            :key="merge.id"
            class="px-5 py-4 space-y-2"
            data-testid="duplicate-merge"
            :data-merge-id="merge.id"
            :data-merge-status="merge.status"
          >
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-semibold text-ink">#{{ merge.id }}</span>
              <span class="text-sm text-text-secondary">
                track {{ merge.sourceTrackId }} → track {{ merge.targetTrackId }}
              </span>
              <span class="rounded-full bg-gray-100 dark:bg-border-dark px-2 py-0.5 text-xs font-semibold text-text-secondary">
                {{ merge.status }}
              </span>
              <span class="text-xs text-text-secondary">{{ reasonLabel(merge.reason) }}</span>
            </div>
            <div class="text-xs text-text-secondary" data-testid="duplicate-merge-items">
              moved {{ itemActionCount(merge, 'moved') }} · absorbed {{ itemActionCount(merge, 'absorbed') }} ·
              kept {{ itemActionCount(merge, 'kept') }} · {{ merge.createdAt }}
            </div>
            <div v-if="merge.status === 'applied'" class="flex flex-wrap items-center gap-2">
              <button
                type="button"
                class="rounded-lg border border-gray-300 dark:border-border-dark px-3 py-1.5 text-xs font-semibold text-ink disabled:opacity-50"
                data-testid="duplicate-undo-request"
                :disabled="busy"
                @click="requestUndo(merge)"
              >Undo merge…</button>
              <span class="text-xs text-text-secondary">Checks first whether anything changed after the merge.</span>
            </div>
            <div
              v-if="merge.status === 'applied' && undoBlockers[merge.id]?.length"
              class="rounded border border-amber-300 bg-amber-50 px-3 py-2 text-xs text-amber-800"
              data-testid="duplicate-undo-blockers"
            >
              <div class="font-semibold">Undo blocked; nothing was restored:</div>
              <ul class="list-disc pl-4">
                <li v-for="blocker in undoBlockers[merge.id]" :key="blocker">{{ blocker }}</li>
              </ul>
            </div>
          </li>
        </ul>
      </section>
    </div>

    <div
      v-if="proposalConfirmation"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 px-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="merge-proposals-confirm-title"
      data-testid="merge-proposals-confirm"
    >
      <div class="w-full max-w-2xl max-h-[85vh] flex flex-col rounded-xl bg-white dark:bg-surface-dark p-6 space-y-4 shadow-xl">
        <h2 id="merge-proposals-confirm-title" class="text-lg font-bold text-ink">
          Merge {{ foldedRows }} {{ foldedRows === 1 ? 'row' : 'rows' }}?
        </h2>
        <ul class="flex-1 min-h-0 overflow-auto space-y-3 text-xs text-text-secondary">
          <li v-for="proposal in proposalConfirmation" :key="proposal.keep.id" data-testid="merge-proposals-confirm-group">
            <div class="font-semibold text-ink">
              Stays: {{ proposal.keep.title }} (track {{ proposal.keep.id }},
              {{ proposal.keep.albumName || 'Unknown album' }})
            </div>
            <div v-for="track in proposal.merge" :key="track.id">
              Merges in: {{ track.title }} (track {{ track.id }}, {{ track.albumName || 'Unknown album' }})
            </div>
          </li>
        </ul>
        <p class="text-xs text-text-secondary">
          Sources, favorites, accounts, playlists, plays, downloads and lyrics end up on the row that
          stays. Audio files are never deleted. All the listed groups are merged together or not at all,
          and each merge can be undone from the merge record.
        </p>
        <div class="flex justify-end gap-2">
          <button
            type="button"
            class="rounded-lg border border-gray-300 dark:border-border-dark px-4 py-2 text-sm font-semibold text-ink"
            data-testid="merge-proposals-cancel"
            :disabled="busy"
            @click="proposalConfirmation = null"
          >Cancel</button>
          <button
            type="button"
            class="rounded-lg bg-primary px-4 py-2 text-sm font-semibold text-on-accent disabled:opacity-50"
            data-testid="merge-proposals-confirm-button"
            :disabled="busy"
            @click="confirmProposals"
          >{{ busy ? 'Merging…' : 'Confirm merge' }}</button>
        </div>
      </div>
    </div>

    <div
      v-if="mergeConfirmation"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 px-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="duplicate-merge-confirm-title"
      data-testid="duplicate-merge-confirm"
    >
      <div class="w-full max-w-lg rounded-xl bg-white dark:bg-surface-dark p-6 space-y-4 shadow-xl">
        <h2 id="duplicate-merge-confirm-title" class="text-lg font-bold text-ink">Confirm manual merge</h2>
        <p class="text-sm text-text-secondary">
          Fold <strong>{{ mergeConfirmation.source.title }}</strong> (track
          {{ mergeConfirmation.source.id }}) into <strong>{{ mergeConfirmation.target.title }}</strong>
          (track {{ mergeConfirmation.target.id }})?
        </p>
        <p class="text-xs text-text-secondary">
          Sources, accounts, playlist entries and the download move to the target; conflicting rows are
          kept in the merge record. Audio files are never deleted. This can be undone while nothing else
          changes.
        </p>
        <div class="flex justify-end gap-2">
          <button
            type="button"
            class="rounded-lg border border-gray-300 dark:border-border-dark px-4 py-2 text-sm font-semibold text-ink"
            data-testid="duplicate-merge-cancel"
            @click="mergeConfirmation = null"
          >Cancel</button>
          <button
            type="button"
            class="rounded-lg bg-primary px-4 py-2 text-sm font-semibold text-on-accent disabled:opacity-50"
            data-testid="duplicate-merge-confirm-button"
            :disabled="busy"
            @click="confirmMerge"
          >{{ busy ? 'Merging…' : 'Confirm merge' }}</button>
        </div>
      </div>
    </div>

    <div
      v-if="undoConfirmation"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 px-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="duplicate-undo-confirm-title"
      data-testid="duplicate-undo-confirm"
    >
      <div class="w-full max-w-lg rounded-xl bg-white dark:bg-surface-dark p-6 space-y-4 shadow-xl">
        <h2 id="duplicate-undo-confirm-title" class="text-lg font-bold text-ink">Confirm undo</h2>
        <p class="text-sm text-text-secondary">
          Restore track {{ undoConfirmation.sourceTrackId }} from merge #{{ undoConfirmation.id }}?
        </p>
        <p class="text-xs text-text-secondary">
          Every row moved by the merge returns to the source and every absorbed row is reinserted with its
          id. Nothing is forced: if something changed after the merge, the undo is rejected.
        </p>
        <div class="flex justify-end gap-2">
          <button
            type="button"
            class="rounded-lg border border-gray-300 dark:border-border-dark px-4 py-2 text-sm font-semibold text-ink"
            data-testid="duplicate-undo-cancel"
            @click="undoConfirmation = null"
          >Cancel</button>
          <button
            type="button"
            class="rounded-lg bg-primary px-4 py-2 text-sm font-semibold text-on-accent disabled:opacity-50"
            data-testid="duplicate-undo-confirm-button"
            :disabled="busy"
            @click="confirmUndo"
          >{{ busy ? 'Restoring…' : 'Confirm undo' }}</button>
        </div>
      </div>
    </div>
  </div>
</template>

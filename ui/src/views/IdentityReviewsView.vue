<script setup lang="ts">
/**
 * IdentityReviewsView.vue — T08b (#383).
 *
 * Human surface for `track_identity_reviews` (0115): the sync imported an
 * ambiguous provider item as its own track and froze both sides of the
 * comparison. This view lists the pending reviews, shows the provider item
 * next to the local candidates, and closes one only when a person presses an
 * action:
 *
 * - merge: the imported track is folded into the selected canonical track;
 *   sources, library entries, favorites, playlist entries and edition links
 *   are preserved;
 * - separate: the two recordings are different; nothing is touched;
 * - dismiss: the evidence no longer applies; nothing is touched.
 *
 * Merge is a two-step action (select a candidate → confirm) because it deletes
 * the imported track row after moving its data.
 *
 * Kind `album` (ADR-0027 §6): empty albums with a barcode. Keep / Dismiss only
 * take the album out of the queue and can be undone; linking to its single
 * twin is the two-step library merge. No action deletes an album on its own.
 */
import PageHeader from '@/components/ui/PageHeader.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import ExplicitBadge from '@/components/ui/ExplicitBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { ICONS } from '@/design/icons'
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useRouter, useRoute, type RouteLocationRaw } from 'vue-router'
import { getPendingPlaylistDuplicates, listPlaylistConflictReviews } from '@/api/playlists'
import { listMetadataReviews } from '@/api/metadataReviews'
import { getTrackDuplicateClusters, getTrackMergeProposals } from '@/api/trackDuplicates'
import { listDownloadReviews, type DownloadReview } from '@/api/downloadReviews'
import DownloadReviewsPanel from '@/components/DownloadReviewsPanel.vue'
import { listLibrarySignals, resolveLibrarySignal, type LibrarySignal } from '@/api/librarySignals'
import {
  getPendingTrackIdentityReviews,
  resolveTrackIdentityReview,
  type IdentityReviewCandidate,
  type IdentityReviewResolution,
  type TrackIdentityReview,
} from '@/api/trackIdentityReviews'
import {
  decideEmptyUpcAlbum,
  linkEmptyUpcAlbum,
  listEmptyUpcAlbums,
  undoEmptyUpcAlbumDecision,
  type EmptyUpcAlbum,
  type EmptyUpcAlbumChoice,
} from '@/api/emptyUpcAlbums'
import { TauriError } from '@/api/tauri'

defineOptions({ name: 'IdentityReviewsView' })

const router = useRouter()
const reviews = ref<TrackIdentityReview[]>([])

// Cola unificada (Stitch 05): identidades se resuelven aquí; el resto de tipos
// se listan y se resuelven en su pantalla, que ya trae sus acciones.
type ReviewKind = 'all' | 'identity' | 'download' | 'conflict' | 'duplicate' | 'metadata' | 'album' | 'quality'
interface QueueItem {
  key: string
  kind: Exclude<ReviewKind, 'all' | 'identity' | 'download' | 'quality'>
  title: string
  detail: string
  /** S-52: pantalla y elemento donde se resuelve. */
  to: RouteLocationRaw
  actionLabel: string
  badge: string
  album?: EmptyUpcAlbum
}
// C-15: el Dashboard y los avisos abren la bandeja en la pestaña que toca (?tab=).
const route = useRoute()
const REVIEW_KINDS: readonly ReviewKind[] = ['all', 'identity', 'download', 'conflict', 'duplicate', 'metadata', 'album', 'quality']
function kindFromQuery(value: unknown): ReviewKind {
  return typeof value === 'string' && (REVIEW_KINDS as readonly string[]).includes(value) ? value as ReviewKind : 'all'
}
const kind = ref<ReviewKind>(kindFromQuery(route?.query?.tab))
watch(() => route?.query?.tab, (tab) => { kind.value = kindFromQuery(tab) })
const queueItems = ref<QueueItem[]>([])
const identityFailed = ref(false)
const queueSources = ref({ conflict: true, duplicate: true, metadata: true, download: true, album: true })
// La cola de álbumes puede tener miles de filas: se pide por páginas.
const ALBUM_PAGE = 100
const albumLimit = ref(ALBUM_PAGE)
const albumTotal = ref(0)
const albumShown = ref(0)
const decidedCount = ref(0)
const decidedAlbums = ref<EmptyUpcAlbum[]>([])
const showDecided = ref(false)
const linkingAlbumId = ref<number | null>(null)
// #939: descargas que esperan Keep anyway / Reject; se resuelven aquí mismo.
const downloadReviews = ref<DownloadReview[]>([])
// Señales de calidad: se aceptan o descartan aquí mismo.
const SIGNAL_LABEL: Record<string, string> = {
  placeholder_title: 'Placeholder title',
  unknown_artist: 'Unknown artist',
  featured_in_title: 'Featured artist in the title',
  qualifier_in_title: 'Extra qualifier in the title',
  all_caps_title: 'Title in capitals',
  lyrics_filler: 'Lyrics look like filler',
  lyrics_translation: 'Lyrics look like a translation',
  lyrics_other_song: 'Lyrics may belong to another song',
  explicit_unflagged: 'Explicit words, not marked explicit',
}
const signals = ref<LibrarySignal[]>([])
const signalTotal = ref(0)
const signalsFailed = ref(false)
const CONFLICT_LABEL: Record<string, string> = {
  membership: 'Track list differs',
  name: 'Name differs',
  description: 'Description differs',
}
const countOf = (k: QueueItem['kind']): number => queueItems.value.filter(i => i.kind === k).length
const tabs = computed(() => [
  { id: 'all' as const, label: 'All', count: totalPending.value },
  { id: 'identity' as const, label: 'Identities', count: reviews.value.length },
  { id: 'download' as const, label: 'Downloads', count: downloadReviews.value.length },
  { id: 'conflict' as const, label: 'Playlist conflicts', count: countOf('conflict') },
  { id: 'duplicate' as const, label: 'Duplicates', count: countOf('duplicate') },
  { id: 'metadata' as const, label: 'Metadata', count: countOf('metadata') },
  { id: 'album' as const, label: 'Albums', count: albumTotal.value },
  { id: 'quality' as const, label: 'Quality', count: signalTotal.value },
])
const showSignals = computed(() => (kind.value === 'all' || kind.value === 'quality') && signals.value.length > 0)
const showIdentity = computed(() => (kind.value === 'all' || kind.value === 'identity') && reviews.value.length > 0)
const showDownloads = computed(() => (kind.value === 'all' || kind.value === 'download') && downloadReviews.value.length > 0)
const visibleQueue = computed(() =>
  kind.value === 'all' ? queueItems.value : queueItems.value.filter(i => i.kind === kind.value),
)
const partial = computed(
  () => identityFailed.value || signalsFailed.value || !queueSources.value.conflict || !queueSources.value.duplicate || !queueSources.value.metadata || !queueSources.value.download || !queueSources.value.album,
)
const emptyTitle = computed(() => {
  switch (kind.value) {
    case 'download': return 'No downloads waiting for a decision'
    case 'conflict': return 'No playlist conflicts'
    case 'duplicate': return 'No duplicates'
    case 'metadata': return 'No metadata reviews'
    case 'album': return 'No empty albums waiting for a decision'
    case 'quality': return 'No quality signals'
    case 'all': return 'No pending reviews'
    default: return 'No ambiguous identities'
  }
})
const hasMoreAlbums = computed(
  () => (kind.value === 'all' || kind.value === 'album') && albumTotal.value > albumShown.value,
)
const showAlbumFooter = computed(
  () => hasMoreAlbums.value || (kind.value === 'album' && decidedCount.value > 0),
)
const nothingVisible = computed(
  () => !showIdentity.value && !showDownloads.value && !showSignals.value && visibleQueue.value.length === 0
    && !showAlbumFooter.value,
)
const totalPending = computed(
  () => reviews.value.length + downloadReviews.value.length + signalTotal.value + albumTotal.value
    + queueItems.value.filter(i => i.kind !== 'album').length,
)

function openQueueItem(item: QueueItem): void {
  void router.push(item.to)
}

// X-40: la pestaña va en la URL para que recargar o volver atrás la conserve.
function selectTab(tab: ReviewKind): void {
  kind.value = tab
  void router.replace({ query: { ...route?.query, tab } })
}

// C-55: flechas, Inicio y Fin recorren las pestañas y mueven el foco.
async function onTabKeydown(event: KeyboardEvent, index: number): Promise<void> {
  const last = tabs.value.length - 1
  const next: Record<string, number> = {
    ArrowRight: index === last ? 0 : index + 1,
    ArrowLeft: index === 0 ? last : index - 1,
    Home: 0,
    End: last,
  }
  const target = next[event.key]
  if (target === undefined) return
  event.preventDefault()
  const list = (event.currentTarget as HTMLElement).parentElement
  selectTab(tabs.value[target].id)
  await nextTick()
  list?.querySelectorAll<HTMLElement>('[role="tab"]')[target]?.focus()
}

function albumDetail(row: EmptyUpcAlbum): string {
  const facts = [row.album.artist, row.album.upc ? `barcode ${row.album.upc}` : null]
  if (row.album.isFavorite) facts.push('favorite')
  const [twin] = row.twins
  if (row.class === 'linkable' && twin) {
    facts.push(`same barcode as “${twin.title}” (${twin.trackCount} tracks)`)
  } else if (row.class === 'no_twin') {
    facts.push('no album with tracks has this barcode')
  } else {
    facts.push(row.twins.length > 1
      ? `${row.twins.length} albums with tracks share this barcode`
      : 'service ids conflict with the album sharing this barcode')
  }
  return facts.filter(Boolean).join(' · ')
}

async function runAlbumAction(action: () => Promise<void>, message: string): Promise<void> {
  if (resolving.value) return
  resolving.value = true
  resolutionError.value = null
  notice.value = null
  try {
    await action()
    notice.value = message
  } catch (cause) {
    resolutionError.value = errorMessage(cause)
  } finally {
    linkingAlbumId.value = null
    await loadQueue()
    resolving.value = false
  }
}

function decideAlbum(row: EmptyUpcAlbum, choice: EmptyUpcAlbumChoice): Promise<void> {
  return runAlbumAction(
    () => decideEmptyUpcAlbum(row.album.id, choice),
    `“${row.album.title}” ${choice}. The album was not changed; you can undo this in Albums.`,
  )
}

function linkAlbum(row: EmptyUpcAlbum): Promise<void> | void {
  const [twin] = row.twins
  if (!twin) return
  if (linkingAlbumId.value !== row.album.id) {
    linkingAlbumId.value = row.album.id
    return
  }
  return runAlbumAction(
    () => linkEmptyUpcAlbum(row.album.id, twin.id),
    `“${row.album.title}” linked to “${twin.title}”. A copy of the database was saved first.`,
  )
}

function undoAlbum(row: EmptyUpcAlbum): Promise<void> | void {
  const decision = row.decision
  if (!decision) return
  return runAlbumAction(
    () => undoEmptyUpcAlbumDecision(decision.id),
    `“${row.album.title}” is waiting for a review again.`,
  )
}

async function toggleDecided(): Promise<void> {
  showDecided.value = !showDecided.value
  await loadQueue()
}

async function showMoreAlbums(): Promise<void> {
  albumLimit.value += ALBUM_PAGE
  await loadQueue()
}

async function loadSignals(): Promise<void> {
  try {
    const result = await listLibrarySignals()
    signals.value = result.signals
    signalTotal.value = result.total
    signalsFailed.value = false
  } catch {
    signals.value = []
    signalTotal.value = 0
    signalsFailed.value = true
  }
}

async function decideSignal(signal: LibrarySignal, accept: boolean): Promise<void> {
  if (resolving.value) return
  resolving.value = true
  resolutionError.value = null
  try {
    await resolveLibrarySignal(signal, accept)
    if (accept) {
      const updated = await listLibrarySignals(signal.track_id)
      const prevForTrack = signals.value.filter((item) => item.track_id === signal.track_id).length
      const firstIdx = signals.value.findIndex((item) => item.track_id === signal.track_id)
      const remaining = signals.value.filter((item) => item.track_id !== signal.track_id)
      if (firstIdx >= 0) {
        remaining.splice(firstIdx, 0, ...updated.signals)
      } else {
        remaining.push(...updated.signals)
      }
      signals.value = remaining
      signalTotal.value = Math.max(0, signalTotal.value + (updated.signals.length - prevForTrack))
    } else {
      const before = signals.value.length
      signals.value = signals.value.filter(
        (item) =>
          !(
            item.track_id === signal.track_id &&
            item.code === signal.code &&
            item.evidence === signal.evidence
          ),
      )
      const removed = before - signals.value.length
      signalTotal.value = Math.max(0, signalTotal.value - removed)
    }
    if (signals.value.length === 0 && signalTotal.value > 0) {
      await loadSignals()
    }
  } catch (cause) {
    resolutionError.value = errorMessage(cause)
  } finally {
    resolving.value = false
  }
}

/** Solo la petición más reciente escribe: una respuesta atrasada se descarta. */
let queueRequest = 0

/** Cada fuente falla por separado: una caída no esconde las demás colas. */
async function loadQueue(): Promise<void> {
  const request = ++queueRequest
  const [conflicts, duplicates, proposals, playlistPairs, metadata, downloads, albums] = await Promise.allSettled([
    listPlaylistConflictReviews(),
    getTrackDuplicateClusters(),
    getTrackMergeProposals(),
    getPendingPlaylistDuplicates(),
    listMetadataReviews('pending'),
    listDownloadReviews(),
    listEmptyUpcAlbums(showDecided.value, albumLimit.value),
  ])
  if (request !== queueRequest) return
  const items: QueueItem[] = []
  queueSources.value = {
    conflict: conflicts.status === 'fulfilled',
    duplicate: duplicates.status === 'fulfilled' && proposals.status === 'fulfilled' && playlistPairs.status === 'fulfilled',
    metadata: metadata.status === 'fulfilled',
    download: downloads.status === 'fulfilled',
    album: albums.status === 'fulfilled',
  }
  const albumList = albums.status === 'fulfilled' ? albums.value : null
  albumTotal.value = albumList?.totalPending ?? 0
  albumShown.value = albumList?.albums.length ?? 0
  decidedCount.value = albumList?.decidedCount ?? 0
  decidedAlbums.value = albumList?.decided ?? []
  downloadReviews.value = downloads.status === 'fulfilled' ? downloads.value : []
  if (conflicts.status === 'fulfilled') {
    for (const c of conflicts.value) {
      const label = CONFLICT_LABEL[c.conflict_kind] ?? c.conflict_kind
      items.push({
        key: `conflict-${c.id}`,
        kind: 'conflict',
        title: c.playlist_name,
        detail: `${label}${c.service_name ? ` · ${c.service_name}` : ''}`,
        to: { name: 'Playlists', query: { playlist: String(c.playlist_id), conflicts: '1', conflict: String(c.id) } },
        actionLabel: 'Resolve in Playlists',
        badge: 'Playlist conflict',
      })
    }
  }
  if (duplicates.status === 'fulfilled') {
    for (const d of duplicates.value) {
      const first = d.tracks[0]
      items.push({
        key: `duplicate-${d.clusterId}`,
        kind: 'duplicate',
        title: first?.title ?? `Cluster #${d.clusterId}`,
        detail: [first?.artistName, `${d.tracks.length} tracks`].filter(Boolean).join(' · '),
        to: { name: 'LibraryDuplicates', query: { cluster: String(d.clusterId) } },
        actionLabel: 'Resolve in Duplicates',
        badge: 'Duplicate',
      })
    }
  }
  if (proposals.status === 'fulfilled') {
    // A pair already listed as a cluster is one decision, not two.
    const clustered = duplicates.status === 'fulfilled'
      ? duplicates.value.map(d => new Set(d.tracks.map(t => t.id)))
      : []
    for (const p of proposals.value) {
      if (clustered.some(ids => [p.keep, ...p.merge].every(t => ids.has(t.id)))) continue
      items.push({
        key: `proposal-${p.rule}-${p.keep.id}`,
        kind: 'duplicate',
        title: p.keep.title,
        detail: [
          p.keep.artistName,
          `${p.merge.length + 1} rows`,
          p.rule === 'same_song' ? 'same song, different ISRC' : 'same recording',
        ].filter(Boolean).join(' · '),
        to: { name: 'LibraryDuplicates', query: { proposal: `${p.rule}-${p.keep.id}` } },
        actionLabel: 'Resolve in Duplicates',
        badge: 'Merge proposal',
      })
    }
  }
  if (playlistPairs.status === 'fulfilled') {
    for (const pair of playlistPairs.value) {
      items.push({
        key: `playlist-duplicate-${pair.review_id}`,
        kind: 'duplicate',
        title: pair.playlist_name,
        detail: `${pair.shared_tracks} of ${pair.union_tracks} tracks shared with “${pair.other_playlist_name}”`,
        to: { name: 'Playlists', query: { playlist: String(pair.playlist_id), duplicates: '1' } },
        actionLabel: 'Resolve in Playlists',
        badge: 'Playlist duplicate',
      })
    }
  }
  if (metadata.status === 'fulfilled') {
    for (const m of metadata.value) {
      const track = [m.track_title ?? `track #${m.track_id}`, m.track_artist].filter(Boolean).join(' — ')
      items.push({
        key: `metadata-${m.id}`,
        kind: 'metadata',
        title: `${m.field} · ${track}`,
        detail: `${m.service_name}: “${m.provider_value}” vs local “${m.local_value}”`,
        to: { name: 'Metadata', query: { reviews: 'pending', review: String(m.id) } },
        actionLabel: 'Resolve in Metadata',
        badge: 'Metadata',
      })
    }
  }
  for (const row of albumList?.albums ?? []) {
    items.push({
      key: `album-${row.album.id}`,
      kind: 'album',
      title: row.album.title,
      detail: albumDetail(row),
      to: { name: 'AlbumDetail', params: { id: String(row.album.id) } },
      actionLabel: 'Open album',
      badge: 'Empty album',
      album: row,
    })
  }
  queueItems.value = items
}
const loading = ref(true)
const error = ref<string | null>(null)
const selectedId = ref<number | null>(null)
const selectedCandidateId = ref<number | null>(null)
const confirmingMerge = ref(false)
const resolving = ref(false)
const resolutionError = ref<string | null>(null)
const notice = ref<string | null>(null)

const selectedReview = computed(
  () => reviews.value.find((review) => review.id === selectedId.value) ?? null,
)

const selectedCandidate = computed(
  () =>
    selectedReview.value?.candidates.find(
      (candidate) => candidate.track_id === selectedCandidateId.value,
    ) ?? null,
)

const canMerge = computed(
  () => selectedReview.value !== null && selectedCandidate.value !== null && !resolving.value,
)

function errorMessage(cause: unknown): string {
  if (cause instanceof TauriError) return cause.message
  if (cause instanceof Error) return cause.message
  return String(cause)
}

function evidence(value: string | null | undefined): string {
  const trimmed = value?.trim()
  return trimmed ? trimmed : '—'
}

function formatDuration(ms: number | null): string {
  if (ms === null || ms <= 0) return '—'
  const totalSeconds = Math.round(ms / 1000)
  const minutes = Math.floor(totalSeconds / 60)
  const seconds = totalSeconds % 60
  return `${minutes}:${String(seconds).padStart(2, '0')}`
}

function formatDelta(ms: number | null): string {
  if (ms === null) return 'duration not published'
  if (ms === 0) return 'exact duration'
  return `±${(ms / 1000).toFixed(1)} s`
}

function reasonLabel(reason: string): string {
  return reason === 'fingerprint_multiple_candidates'
    ? 'Several local tracks match artist, title and duration'
    : reason
}

function candidateLabel(candidate: IdentityReviewCandidate): string {
  const artist = evidence(candidate.artist)
  return `${evidence(candidate.title)} — ${artist}`
}

function serviceAccountLabel(review: TrackIdentityReview): string {
  if (review.account_name) return `${review.service_name} · ${review.account_name}`
  return review.service_name
}

function selectReview(review: TrackIdentityReview): void {
  selectedId.value = review.id
  selectedCandidateId.value = null
  confirmingMerge.value = false
  resolutionError.value = null
  notice.value = null
}

function reconcileSelection(): void {
  if (reviews.value.length === 0) {
    selectedId.value = null
    selectedCandidateId.value = null
    confirmingMerge.value = false
    return
  }
  if (!reviews.value.some((review) => review.id === selectedId.value)) {
    selectReview(reviews.value[0])
  }
}

async function load(): Promise<void> {
  loading.value = true
  error.value = null
  resolutionError.value = null
  notice.value = null
  try {
    let identityError: unknown = null
    try {
      reviews.value = await getPendingTrackIdentityReviews()
      reconcileSelection()
    } catch (cause) {
      identityError = cause
      reviews.value = []
    }
    // Las demás colas cargan aunque falle la de identidades.
    await Promise.all([loadQueue(), loadSignals()])
    identityFailed.value = identityError !== null
    if (identityError !== null && queueItems.value.length === 0 && downloadReviews.value.length === 0 && signals.value.length === 0) {
      error.value = errorMessage(identityError)
    }
  } catch (cause) {
    error.value = errorMessage(cause)
  } finally {
    loading.value = false
  }
}

function noticeFor(
  resolution: IdentityReviewResolution,
  result: Awaited<ReturnType<typeof resolveTrackIdentityReview>>,
  review: TrackIdentityReview,
  candidate: IdentityReviewCandidate | null,
): string {
  if (resolution === 'merged') {
    const summary = result.merge
    const moved = summary
      ? ` ${summary.sources_moved} source(s) and ${summary.memberships_moved} membership(s) moved.`
      : ''
    return `Merged “${evidence(candidate?.title)}” into track #${result.merged_track_id}.${moved}`
  }
  if (resolution === 'separate') {
    return `Review #${review.id} closed as separate. No track was changed.`
  }
  return `Review #${review.id} dismissed. No track was changed.`
}

async function applyResolution(resolution: IdentityReviewResolution): Promise<void> {
  const review = selectedReview.value
  if (!review || resolving.value) return
  if (resolution === 'merged' && selectedCandidateId.value === null) {
    resolutionError.value = 'Select the canonical track this item belongs to.'
    return
  }

  const chosenCandidate = selectedCandidate.value
  resolving.value = true
  resolutionError.value = null
  notice.value = null
  try {
    const result = await resolveTrackIdentityReview(
      review.id,
      resolution,
      resolution === 'merged' ? selectedCandidateId.value : null,
    )
    const message = noticeFor(resolution, result, review, chosenCandidate)
    confirmingMerge.value = false
    await load()
    notice.value = message
  } catch (cause) {
    resolutionError.value = errorMessage(cause)
  } finally {
    resolving.value = false
  }
}

async function onDownloadResolved(message: string): Promise<void> {
  resolutionError.value = null
  await load()
  notice.value = message
}

function onDownloadFailed(message: string): void {
  notice.value = null
  resolutionError.value = message
}

onMounted(load)
</script>

<template>
  <div class="identity-reviews h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.reviews"
        eyebrow="Collection"
        title="Reviews"
        subtitle="Ambiguous imports the sync did not merge. Choose what each provider item really is."
      >
        <template #badges>
          <AppBadge tone="warn" data-testid="identity-reviews-pending">{{ totalPending }} pending</AppBadge>
        </template>
        <template #actions>
          <div role="tablist" aria-label="Review types" class="view-tabs">
            <button
              v-for="(tab, index) in tabs"
              :id="`reviews-tab-${tab.id}`"
              :key="tab.id"
              type="button"
              role="tab"
              aria-controls="reviews-tabpanel"
              :tabindex="kind === tab.id ? 0 : -1"
              :aria-selected="kind === tab.id"
              :data-testid="`reviews-tab-${tab.id}`"
              class="view-tab target-min"
              @click="selectTab(tab.id)"
              @keydown="onTabKeydown($event, index)"
            >
              {{ tab.label }} <span class="view-tab__count">({{ tab.count }})</span>
            </button>
          </div>
          <button
            type="button"
            data-testid="identity-reviews-refresh"
            class="btn btn--compact btn--secondary"
            :disabled="loading || resolving"
            @click="load"
          >
            <AppIcon :name="ICONS.sync.retry" size="sm" />
            Refresh
          </button>
        </template>
      </PageHeader>
    </div>

    <div
      id="reviews-tabpanel"
      role="tabpanel"
      :aria-labelledby="`reviews-tab-${kind}`"
      class="page-body flex-1 min-h-0 overflow-y-auto custom-scrollbar"
    >
      <div v-if="resolutionError" data-testid="identity-resolution-error" class="mb-3">
        <ErrorMessage variant="inline" title="The review could not be resolved." :message="resolutionError" />
      </div>
      <p
        v-if="notice"
        data-testid="identity-resolution-notice"
        class="mb-3 text-sm text-ok rounded-lg border border-ok/30 bg-ok/10 px-3 py-2"
        role="status"
      >
        {{ notice }}
      </p>

      <div v-if="loading" data-testid="identity-reviews-loading">
        <SkeletonRows :count="6" label="Loading identity reviews…" />
      </div>

      <div v-else-if="error" data-testid="identity-reviews-error">
        <ErrorMessage
          title="The review queue could not be loaded."
          :message="error"
          retry-label="Retry"
          retry-testid="identity-reviews-retry"
          @retry="load"
        />
      </div>

      <div v-else-if="nothingVisible" data-testid="identity-reviews-empty" class="h-full flex items-center justify-center">
        <div class="flex flex-col items-center">
        <EmptyState
          :icon="ICONS.status.ready"
          :title="emptyTitle"
          :hint="kind === 'identity' || kind === 'all'
            ? 'Every imported track was linked unambiguously. New reviews appear here after a sync finds more than one local track that matches an artist, title and duration.'
            : 'Nothing pending in this queue.'"
        />
        <p v-if="partial" class="mt-3 text-xs text-warn" data-testid="reviews-queue-partial">
          Some review sources could not be read; their counts may be incomplete.
        </p>
        </div>
      </div>

      <template v-else>
      <div v-if="showIdentity" class="reviews-split min-h-0 fluid-gap items-start">
        <aside
          class="reviews-split__list max-h-full min-h-0 overflow-y-auto custom-scrollbar rounded-xl border border-line bg-surface divide-y divide-line/60"
          aria-label="Pending identity reviews"
        >
          <button
            v-for="review in reviews"
            :key="review.id"
            type="button"
            :data-testid="`identity-review-item-${review.id}`"
            :aria-current="review.id === selectedId ? 'true' : undefined"
            :class="[
              'w-full text-left px-4 py-(--density-card-pad) transition-colors',
              review.id === selectedId
                ? 'bg-accent-soft'
                : 'hover:bg-elevated'
            ]"
            @click="selectReview(review)"
          >
            <div class="flex items-start justify-between gap-2">
              <p class="font-semibold text-sm text-ink truncate">
                {{ evidence(review.incoming_title) }}
              </p>
              <span class="text-label-sm font-mono text-ink-3 shrink-0">
                #{{ review.id }}
              </span>
            </div>
            <p class="text-xs text-ink-2 truncate mt-0.5">
              {{ evidence(review.incoming_artist) }} · {{ serviceAccountLabel(review) }}
            </p>
            <div class="flex items-center gap-2 mt-2">
              <AppBadge tone="warn">
                {{ review.candidates.length }} local candidate{{ review.candidates.length === 1 ? '' : 's' }}
              </AppBadge>
            </div>
          </button>
        </aside>

        <section
          v-if="selectedReview"
          data-testid="identity-review-detail"
          class="reviews-split__detail max-h-full min-h-0 overflow-y-auto custom-scrollbar rounded-xl border border-line bg-surface fluid-panel-pad space-y-4"
          :aria-label="`Identity review ${selectedReview.id}`"
        >
          <div class="flex items-start justify-between gap-4 border-b border-line pb-4">
            <div class="min-w-0">
              <p class="text-label-sm font-mono text-accent-ink uppercase tracking-wider">Review #{{ selectedReview.id }}</p>
              <h2 class="text-lg font-bold text-ink mt-0.5 break-words">
                {{ evidence(selectedReview.incoming_title) }} — {{ evidence(selectedReview.incoming_artist) }}
              </h2>
              <p class="text-xs text-ink-2 mt-1">
                {{ serviceAccountLabel(selectedReview) }} · item {{ selectedReview.service_track_id }}
              </p>
            </div>
            <AppBadge tone="warn" class="shrink-0">pending</AppBadge>
          </div>

          <p class="text-sm text-ink-2">
            {{ reasonLabel(selectedReview.reason) }}. Nothing is merged until you confirm it.
          </p>

          <div class="space-y-4">
            <article class="rounded-xl border border-line fluid-card-pad bg-lowest">
              <h3 class="text-label-sm font-semibold uppercase tracking-wider text-accent-ink mb-3">Provider item</h3>
              <dl class="reviews-meta-grid gap-x-6 gap-y-2 text-sm">
                <div class="flex justify-between gap-3">
                  <dt class="text-ink-2 shrink-0">Title</dt>
                  <dd class="text-ink text-right font-medium flex items-center justify-end gap-1 min-w-0">
                    <span class="truncate">{{ evidence(selectedReview.incoming_title) }}</span>
                    <ExplicitBadge :explicit="selectedReview.incoming_explicit" />
                  </dd>
                </div>
                <div class="flex justify-between gap-3">
                  <dt class="text-ink-2 shrink-0">Artist</dt>
                  <dd class="text-ink text-right truncate">{{ evidence(selectedReview.incoming_artist) }}</dd>
                </div>
                <div class="flex justify-between gap-3">
                  <dt class="text-ink-2 shrink-0">Album</dt>
                  <dd class="text-ink text-right truncate">{{ evidence(selectedReview.incoming_album) }}</dd>
                </div>
                <div class="flex justify-between gap-3">
                  <dt class="text-ink-2 shrink-0">Duration</dt>
                  <dd class="text-ink text-right font-mono text-xs tabular-nums">{{ formatDuration(selectedReview.incoming_duration_ms) }}</dd>
                </div>
                <div class="reviews-meta-span flex justify-between gap-3">
                  <dt class="text-ink-2 shrink-0">ISRC</dt>
                  <dd class="text-ink text-right font-mono text-xs">{{ evidence(selectedReview.incoming_isrc) }}</dd>
                </div>
              </dl>
              <p v-if="selectedReview.linked_track_id !== null" class="text-xs text-ink-2 mt-3">
                Imported as track #{{ selectedReview.linked_track_id }}. A merge folds that row into the track you choose.
              </p>
              <p v-else class="text-xs text-ink-2 mt-3">
                This item is no longer linked to a library track; only “Keep separate” or “Dismiss” can close it.
              </p>
            </article>

            <article class="rounded-xl border border-line fluid-card-pad">
              <h3 class="text-label-sm font-semibold uppercase tracking-wider text-accent-ink mb-3">Local candidates</h3>
              <p v-if="selectedReview.candidates.length === 0" class="text-sm text-ink-2">
                The frozen evidence has no candidates; do not merge it.
              </p>
              <ul v-else class="space-y-2" role="radiogroup" aria-label="Canonical track to keep">
                <li v-for="candidate in selectedReview.candidates" :key="candidate.track_id">
                  <label
                    :data-testid="`identity-candidate-${candidate.track_id}`"
                    :class="[
                      'flex items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 cursor-pointer transition-colors',
                      candidate.track_id === selectedCandidateId
                        ? 'border-accent/60 bg-accent-soft'
                        : 'border-line bg-lowest/60 hover:border-accent/40'
                    ]"
                  >
                    <span class="flex items-start gap-3 min-w-0 flex-1">
                      <input
                        v-model="selectedCandidateId"
                        type="radio"
                        name="identity-canonical-track"
                        class="mt-1 accent-accent shrink-0"
                        :value="candidate.track_id"
                      />
                      <span class="min-w-0 flex-1">
                        <span class="flex items-center gap-1 text-sm font-medium text-ink min-w-0">
                          <span class="truncate">{{ candidateLabel(candidate) }}</span>
                          <ExplicitBadge :explicit="candidate.explicit" />
                        </span>
                        <span class="block text-xs text-ink-2 truncate">
                          {{ evidence(candidate.album) }} · {{ formatDuration(candidate.duration_ms) }} · track #{{ candidate.track_id }}
                        </span>
                        <span
                          v-if="candidate.merged_into !== null"
                          class="block text-xs text-warn mt-0.5"
                          :data-testid="`identity-candidate-merged-${candidate.track_id}`"
                          :data-merged-into="candidate.merged_into"
                        >
                          Already merged into track #{{ candidate.merged_into }}; merging here uses that track.
                        </span>
                        <span v-if="candidate.isrc" class="block text-xs font-mono text-ink-2 mt-0.5">
                          ISRC {{ candidate.isrc }}
                        </span>
                      </span>
                    </span>
                    <span
                      :class="[
                        'shrink-0 font-mono text-xs tabular-nums px-2 py-0.5 rounded-md border border-line bg-surface',
                        candidate.duration_delta_ms === 0 ? 'text-ok' : 'text-ink-2',
                      ]"
                    >
                      {{ formatDelta(candidate.duration_delta_ms) }}
                    </span>
                  </label>
                </li>
              </ul>
            </article>
          </div>

          <div
            v-if="confirmingMerge"
            data-testid="identity-merge-confirmation"
            class="mt-4 rounded-xl border border-warn/40 bg-warn/10 px-4 py-3"
            role="alertdialog"
            aria-labelledby="identity-merge-confirmation-title"
          >
            <p id="identity-merge-confirmation-title" class="text-sm font-semibold text-warn">
              Merge into track #{{ selectedCandidate?.merged_into ?? selectedCandidateId }}?
            </p>
            <p class="text-xs text-ink-2 mt-1">
              The imported track will be removed after its sources, library memberships, favorites
              and playlist entries move to the chosen track. This cannot be undone from this view.
            </p>
            <div class="flex flex-wrap items-center justify-end gap-2 mt-3 pt-3 border-t border-warn/25">
              <button
                type="button"
                data-testid="identity-cancel-merge"
                class="btn btn--secondary btn--compact target-min"
                :disabled="resolving"
                @click="confirmingMerge = false"
              >
                Cancel
              </button>
              <button
                type="button"
                data-testid="identity-confirm-merge"
                class="btn btn--primary btn--compact target-min"
                :disabled="resolving"
                @click="applyResolution('merged')"
              >
                Confirm merge
              </button>
            </div>
          </div>

          <div v-else class="pt-4 border-t border-line flex flex-wrap items-center justify-end gap-2">
            <span v-if="resolving" class="text-xs text-ink-2 mr-auto" role="status">Saving…</span>
            <button
              type="button"
              data-testid="identity-resolve-dismissed"
              class="btn btn--ghost btn--compact target-min"
              :disabled="resolving"
              @click="applyResolution('dismissed')"
            >
              Dismiss evidence
            </button>
            <button
              type="button"
              data-testid="identity-resolve-separate"
              class="btn btn--secondary btn--compact target-min"
              :disabled="resolving"
              @click="applyResolution('separate')"
            >
              They are different
            </button>
            <button
              type="button"
              data-testid="identity-merge"
              class="btn btn--primary btn--compact target-min"
              :disabled="!canMerge"
              @click="confirmingMerge = true"
            >
              Merge into selected track
            </button>
          </div>
        </section>
      </div>

      <DownloadReviewsPanel
        v-if="showDownloads"
        :class="showIdentity ? 'mt-4' : ''"
        :reviews="downloadReviews"
        @resolved="onDownloadResolved"
        @failed="onDownloadFailed"
      />

      <section
        v-if="visibleQueue.length > 0"
        class="mt-4 rounded-xl border border-line bg-surface divide-y divide-line/60"
        aria-label="Other pending reviews"
        data-testid="reviews-queue"
      >
        <div
          v-for="item in visibleQueue"
          :key="item.key"
          class="flex items-center gap-3 px-4 py-3"
          data-testid="reviews-queue-item"
          :data-kind="item.kind"
        >
          <AppBadge tone="warn">{{ item.badge }}</AppBadge>
          <div class="min-w-0 flex-1">
            <p class="text-sm font-medium text-ink truncate">{{ item.title }}</p>
            <p class="text-xs text-ink-2 truncate">{{ item.detail }}</p>
          </div>
          <template v-if="item.album">
            <button
              v-if="item.album.class === 'linkable'"
              type="button"
              class="btn btn--compact"
              :class="linkingAlbumId === item.album.album.id ? 'btn--primary' : 'btn--secondary'"
              :data-testid="`reviews-album-link-${item.album.album.id}`"
              :data-confirming="linkingAlbumId === item.album.album.id"
              :disabled="resolving"
              @click="linkAlbum(item.album)"
            >
              {{ linkingAlbumId === item.album.album.id ? 'Confirm link' : 'Link to twin' }}
            </button>
            <button
              type="button"
              class="btn btn--compact btn--secondary"
              :data-testid="`reviews-album-keep-${item.album.album.id}`"
              :disabled="resolving"
              @click="decideAlbum(item.album, 'kept')"
            >
              Keep
            </button>
            <button
              type="button"
              class="btn btn--compact btn--ghost"
              :data-testid="`reviews-album-dismiss-${item.album.album.id}`"
              :disabled="resolving"
              @click="decideAlbum(item.album, 'dismissed')"
            >
              Dismiss
            </button>
          </template>
          <button type="button" class="btn btn--compact btn--secondary" @click="openQueueItem(item)">
            {{ item.actionLabel }}
          </button>
        </div>
      </section>
      <section v-if="showAlbumFooter" class="mt-3 space-y-2" aria-label="Empty albums">
        <div v-if="hasMoreAlbums" class="flex items-center gap-3 px-1 text-xs text-ink-2">
          <span>Showing {{ albumShown }} of {{ albumTotal }} empty albums.</span>
          <button
            type="button"
            class="btn btn--compact btn--secondary"
            data-testid="reviews-album-more"
            :disabled="resolving"
            @click="showMoreAlbums"
          >
            Show more
          </button>
        </div>
        <button
          v-if="kind === 'album' && decidedCount > 0"
          type="button"
          class="btn btn--compact btn--ghost"
          data-testid="reviews-album-decided-toggle"
          :aria-expanded="showDecided"
          @click="toggleDecided"
        >
          {{ showDecided ? 'Hide' : 'Show' }} decided ({{ decidedCount }})
        </button>
        <div
          v-if="kind === 'album' && showDecided && decidedAlbums.length > 0"
          class="rounded-xl border border-line bg-surface divide-y divide-line/60"
        >
          <div
            v-for="row in decidedAlbums"
            :key="row.album.id"
            class="flex items-center gap-3 px-4 py-3"
            data-testid="reviews-album-decided"
            :data-decision="row.decision?.decision"
          >
            <AppBadge>{{ row.decision?.decision === 'kept' ? 'Kept' : 'Dismissed' }}</AppBadge>
            <div class="min-w-0 flex-1">
              <p class="text-sm font-medium text-ink truncate">{{ row.album.title }}</p>
              <p class="text-xs text-ink-2 truncate">{{ albumDetail(row) }}</p>
            </div>
            <button
              type="button"
              class="btn btn--compact btn--secondary"
              :data-testid="`reviews-album-undo-${row.album.id}`"
              :disabled="resolving"
              @click="undoAlbum(row)"
            >
              Undo
            </button>
          </div>
        </div>
      </section>
      <section
        v-if="showSignals"
        class="mt-3 rounded-xl border border-line bg-surface divide-y divide-line/60"
        aria-label="Library quality signals"
        data-testid="reviews-signals"
      >
        <div
          v-for="signal in signals"
          :key="`${signal.track_id}-${signal.code}-${signal.evidence}`"
          class="flex flex-wrap items-center gap-3 px-4 py-3"
          data-testid="reviews-signal"
          :data-code="signal.code"
        >
          <AppBadge tone="warn">{{ SIGNAL_LABEL[signal.code] ?? signal.code }}</AppBadge>
          <div class="min-w-0 flex-1">
            <p class="text-sm font-medium text-ink truncate">{{ signal.title }}</p>
            <p class="text-xs text-ink-2 truncate">
              {{ signal.proposed_title ? `New title: ${signal.proposed_title}` : evidence(signal.artist) }}
            </p>
          </div>
          <button
            v-if="signal.can_accept"
            type="button"
            class="btn btn--compact btn--secondary"
            data-testid="reviews-signal-accept"
            :disabled="resolving"
            @click="decideSignal(signal, true)"
          >
            {{ signal.proposed_title ? 'Apply title' : 'Mark explicit' }}
          </button>
          <button
            type="button"
            class="btn btn--compact btn--secondary"
            data-testid="reviews-signal-dismiss"
            :disabled="resolving"
            @click="decideSignal(signal, false)"
          >
            Dismiss
          </button>
        </div>
        <p v-if="signalTotal > signals.length" class="px-4 py-3 text-xs text-ink-2">
          Showing {{ signals.length }} of {{ signalTotal }}. Resolve some to see the rest.
        </p>
      </section>
      <p
        v-if="partial"
        class="mt-3 text-xs text-warn"
        data-testid="reviews-queue-partial"
      >
        Some review sources could not be read; their counts may be incomplete.
      </p>
      </template>
    </div>
  </div>
</template>

<style scoped>
/* X-42: split columns follow #page-content width, not window width. */
.reviews-split {
  display: grid;
  grid-template-columns: repeat(12, minmax(0, 1fr));
}

.reviews-split__list {
  grid-column: span 5 / span 5;
}

.reviews-split__detail {
  grid-column: span 7 / span 7;
}

.reviews-meta-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
}

.reviews-meta-span {
  grid-column: span 2 / span 2;
}

@container page-content (max-width: 899px) {
  .reviews-split {
    grid-template-columns: minmax(0, 1fr);
  }

  .reviews-split__list,
  .reviews-split__detail {
    grid-column: auto;
  }
}

@container page-content (max-width: 559px) {
  .reviews-meta-grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .reviews-meta-span {
    grid-column: auto;
  }
}
</style>
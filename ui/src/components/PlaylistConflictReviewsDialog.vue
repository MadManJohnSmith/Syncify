<template>
  <BaseModal
    :open="open"
    title="Playlist conflicts"
    :subtitle="`${reviews.length} pending. Nothing changes until you choose a side.`"
    size="lg"
    close-label="Close conflict review"
    data-testid="playlist-conflict-reviews-dialog"
    @close="emit('close')"
  >
    <EmptyState
      v-if="!reviews.length"
      compact
      :icon="ICONS.status.ready"
      title="No playlist conflicts need review."
      data-testid="playlist-conflict-reviews-empty"
    />

    <div v-else class="-my-4 divide-y divide-line">
      <div
        v-for="review in reviews"
        :key="review.id"
        class="py-4 space-y-3 outline-2 outline-transparent"
        :class="review.id === focusId ? 'bg-accent-soft rounded-lg px-2' : ''"
        :data-testid="`playlist-conflict-review-${review.id}`"
        :tabindex="review.id === focusId ? -1 : undefined"
        :data-autofocus="review.id === focusId ? '' : undefined"
        :aria-current="review.id === focusId ? 'true' : undefined"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <p class="text-sm font-semibold text-ink truncate">
              {{ review.playlist_name }}
              <span v-if="review.service_name" class="font-normal text-ink-2">· {{ review.service_name }}</span>
            </p>
            <p class="text-xs text-ink-2 mt-1">{{ kindLabel(review.conflict_kind) }}</p>
          </div>
          <AppBadge tone="warn" class="shrink-0">Needs review</AppBadge>
        </div>

        <!-- P-16: qué pistas cambia «Use provider», por nombre. -->
        <div
          v-if="review.conflict_kind === 'membership'"
          class="p-3 rounded-lg bg-elevated text-xs space-y-2"
          :data-testid="`conflict-diff-${review.id}`"
        >
          <p class="text-ink-2">
            Yours: {{ valueLabel(review, 'local') }} · Provider: {{ valueLabel(review, 'provider') }}
          </p>
          <div v-for="group in diffGroups(review)" :key="group.label">
            <p class="font-semibold text-ink">{{ group.label }} ({{ group.tracks.length }})</p>
            <ul class="max-h-32 overflow-y-auto custom-scrollbar select-text" :data-testid="`conflict-${group.kind}-${review.id}`">
              <li v-for="(track, index) in group.tracks" :key="`${track.track_id}:${index}`" :class="group.tone">
                {{ group.sign }} {{ track.title ?? `Unknown track (no longer in the library)` }}<template v-if="track.artist_name"> — {{ track.artist_name }}</template>
              </li>
            </ul>
          </div>
          <p v-if="!diffGroups(review).length" class="text-ink-2">Same tracks, in a different order.</p>
        </div>

        <div v-else class="grid grid-cols-2 gap-3 text-xs">
          <div class="p-3 rounded-lg bg-elevated">
            <p class="font-semibold text-ink mb-1">Your local value</p>
            <p class="text-ink-2 break-words select-text">{{ valueLabel(review, 'local') }}</p>
          </div>
          <div class="p-3 rounded-lg bg-elevated">
            <p class="font-semibold text-ink mb-1">Provider value</p>
            <p class="text-ink-2 break-words select-text">{{ valueLabel(review, 'provider') }}</p>
          </div>
        </div>

        <div class="flex justify-end gap-2">
          <button
            type="button"
            :data-testid="`conflict-dismiss-${review.id}`"
            :disabled="busy"
            class="btn btn--ghost btn--compact mr-auto"
            title="Keep the playlist as it is and remove this item from the review list"
            @click="emit('resolve', review.id, 'dismiss')"
          >
            Dismiss
          </button>
          <button
            type="button"
            :data-testid="`conflict-keep-local-${review.id}`"
            :disabled="busy"
            class="btn btn--secondary btn--compact"
            @click="emit('resolve', review.id, 'local')"
          >
            Keep local
          </button>
          <button
            type="button"
            :data-testid="`conflict-use-provider-${review.id}`"
            :disabled="busy"
            class="btn btn--primary btn--compact"
            @click="emit('resolve', review.id, 'provider')"
          >
            Use provider
          </button>
        </div>
      </div>
    </div>
  </BaseModal>
</template>

<script setup lang="ts">
import BaseModal from '@/components/ui/BaseModal.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import { ICONS } from '@/design/icons'
import type {
  PlaylistConflictKind,
  PlaylistConflictResolution,
  PlaylistConflictReview,
} from '@/api/types'

defineProps<{
  open: boolean
  reviews: PlaylistConflictReview[]
  busy?: boolean
  /** The review a deep link points at: highlighted and focused on open. */
  focusId?: number | null
}>()

const emit = defineEmits<{
  (event: 'resolve', reviewId: number, resolution: PlaylistConflictResolution): void
  (event: 'close'): void
}>()

function kindLabel(kind: PlaylistConflictKind): string {
  return kind === 'membership' ? 'Membership conflict' : 'Name conflict'
}

function valueLabel(review: PlaylistConflictReview, side: 'local' | 'provider'): string {
  if (review.conflict_kind === 'name') {
    const value = side === 'local' ? review.local_value : review.provider_value
    return value ?? '—'
  }
  const trackIds = side === 'local' ? review.local_track_ids : review.provider_track_ids
  const decoded = trackIds ?? parseTrackIds(side === 'local' ? review.local_value : review.provider_value)
  if (!decoded) return '—'
  return `${decoded.length} track${decoded.length === 1 ? '' : 's'}`
}

function diffGroups(review: PlaylistConflictReview) {
  return [
    { kind: 'added', label: 'Using the provider adds', sign: '+', tone: 'text-ok', tracks: review.provider_added ?? [] },
    { kind: 'removed', label: 'Using the provider removes', sign: '−', tone: 'text-error', tracks: review.provider_removed ?? [] },
  ].filter(group => group.tracks.length)
}

function parseTrackIds(raw: string | null): number[] | null {
  if (!raw) return null
  try {
    const parsed = JSON.parse(raw)
    return Array.isArray(parsed) && parsed.every(id => typeof id === 'number') ? parsed : null
  } catch {
    return null
  }
}
</script>

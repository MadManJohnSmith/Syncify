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
        class="py-4 space-y-3"
        :data-testid="`playlist-conflict-review-${review.id}`"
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

        <div class="grid grid-cols-2 gap-3 text-xs">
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

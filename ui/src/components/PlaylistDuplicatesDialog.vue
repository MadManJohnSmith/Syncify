<template>
  <BaseModal
    :open="open"
    title="Possible duplicates"
    subtitle="Same name and at least 90% of the same tracks. Nothing is merged until you decide; merging keeps every playlist and source."
    size="xl"
    close-label="Close duplicate review"
    data-testid="playlist-duplicates-dialog"
    @close="emit('close')"
  >
    <EmptyState
      v-if="!candidates.length"
      compact
      :icon="ICONS.status.ready"
      title="No possible duplicates for this playlist."
      data-testid="playlist-duplicates-empty"
    />

    <div v-else class="-my-4 divide-y divide-line">
          <div
            v-for="candidate in candidates"
            :key="candidate.review_id"
            class="py-4 space-y-3"
            :data-testid="`playlist-duplicate-${candidate.other_playlist_id}`"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <p class="text-sm font-semibold text-ink truncate">
                  {{ candidate.other_playlist_name }}
                  <span v-if="sourceLabel(candidate)" class="font-normal text-ink-2">· {{ sourceLabel(candidate) }}</span>
                </p>
                <p class="text-xs text-ink-2 mt-1" data-testid="playlist-duplicate-similarity">
                  {{ similarityLabel(candidate) }} similar · {{ candidate.shared_tracks }} of {{ candidate.union_tracks }} tracks in common
                </p>
              </div>
              <AppBadge :tone="candidate.status === 'merged' ? 'ok' : 'warn'" class="shrink-0">
                {{ candidate.status === 'merged' ? 'Merged' : 'Possible duplicate' }}
              </AppBadge>
            </div>

            <div class="grid grid-cols-2 gap-3 text-xs">
              <div class="p-3 rounded-lg bg-elevated" :data-testid="`playlist-duplicate-only-here-${candidate.other_playlist_id}`">
                <p class="font-semibold text-ink mb-1">
                  Only in this playlist ({{ candidate.only_in_playlist.length }})
                </p>
                <ul class="space-y-0.5 text-ink-2">
                  <li v-for="track in candidate.only_in_playlist" :key="track.track_id" class="truncate">
                    {{ trackLabel(track) }}
                  </li>
                  <li v-if="!candidate.only_in_playlist.length">—</li>
                </ul>
              </div>
              <div class="p-3 rounded-lg bg-elevated" :data-testid="`playlist-duplicate-only-other-${candidate.other_playlist_id}`">
                <p class="font-semibold text-ink mb-1">
                  Only in “{{ candidate.other_playlist_name }}” ({{ candidate.only_in_other.length }})
                </p>
                <ul class="space-y-0.5 text-ink-2">
                  <li v-for="track in candidate.only_in_other" :key="track.track_id" class="truncate">
                    {{ trackLabel(track) }}
                  </li>
                  <li v-if="!candidate.only_in_other.length">—</li>
                </ul>
              </div>
            </div>

            <div class="flex justify-end gap-2">
              <button
                type="button"
                :data-testid="`duplicate-dismiss-${candidate.other_playlist_id}`"
                :disabled="busy"
                :aria-label="formatActionLabel(dismissLabel(candidate), candidate.other_playlist_name)"
                class="btn btn--secondary btn--compact"
                @click="emit('decide', candidate.other_playlist_id, 'dismiss')"
              >
                {{ dismissLabel(candidate) }}
              </button>
              <button
                v-if="candidate.status !== 'merged'"
                type="button"
                :data-testid="`duplicate-merge-${candidate.other_playlist_id}`"
                :disabled="busy"
                :aria-label="formatActionLabel('Merge', candidate.other_playlist_name)"
                class="btn btn--primary btn--compact"
                @click="emit('decide', candidate.other_playlist_id, 'merge')"
              >
                Merge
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
import { formatActionLabel } from '@/utils/actionLabel'
import type {
  PlaylistDuplicateCandidate,
  PlaylistDuplicateDecision,
  PlaylistDuplicateDiffTrack,
} from '@/api/types'

defineProps<{
  open: boolean
  candidates: PlaylistDuplicateCandidate[]
  busy?: boolean
}>()

const emit = defineEmits<{
  (event: 'decide', otherPlaylistId: number, decision: PlaylistDuplicateDecision): void
  (event: 'close'): void
}>()

function similarityLabel(candidate: PlaylistDuplicateCandidate): string {
  return `${(candidate.similarity_permille / 10).toFixed(1)}%`
}

function sourceLabel(candidate: PlaylistDuplicateCandidate): string {
  return [candidate.other_service_name, candidate.other_account_name].filter(Boolean).join(' · ')
}

function trackLabel(track: PlaylistDuplicateDiffTrack): string {
  return track.artist_name ? `${track.title} — ${track.artist_name}` : track.title
}

function dismissLabel(candidate: PlaylistDuplicateCandidate): string {
  return candidate.status === 'merged' ? 'Separate' : 'Not a duplicate'
}
</script>

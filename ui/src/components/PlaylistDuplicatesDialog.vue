<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 bg-black/60 flex items-center justify-center z-[200] p-8"
      data-testid="playlist-duplicates-dialog"
      @click.self="emit('close')"
    >
      <div class="bg-white dark:bg-surface-dark rounded-2xl w-full max-w-3xl max-h-[80vh] flex flex-col overflow-hidden shadow-2xl">
        <div class="px-6 py-4 border-b border-gray-200 dark:border-border-dark flex items-start justify-between gap-4">
          <div>
            <h3 class="text-lg font-semibold text-gray-900 dark:text-white">Possible duplicates</h3>
            <p class="text-xs text-gray-500 mt-1">
              Same name and at least 90% of the same tracks. Nothing is merged until you decide;
              merging keeps every playlist and source.
            </p>
          </div>
          <button
            type="button"
            aria-label="Close duplicate review"
            class="p-1 rounded hover:bg-gray-100 dark:hover:bg-surface-highlight"
            @click="emit('close')"
          >
            <span class="material-symbols-outlined text-gray-500">close</span>
          </button>
        </div>

        <div v-if="!candidates.length" class="p-8 text-center text-sm text-gray-500" data-testid="playlist-duplicates-empty">
          No possible duplicates for this playlist.
        </div>

        <div v-else class="flex-1 overflow-y-auto custom-scrollbar divide-y divide-gray-200 dark:divide-border-dark">
          <div
            v-for="candidate in candidates"
            :key="candidate.review_id"
            class="p-5 space-y-3"
            :data-testid="`playlist-duplicate-${candidate.other_playlist_id}`"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <p class="text-sm font-semibold text-gray-900 dark:text-white truncate">
                  {{ candidate.other_playlist_name }}
                  <span v-if="sourceLabel(candidate)" class="font-normal text-gray-500">· {{ sourceLabel(candidate) }}</span>
                </p>
                <p class="text-xs text-gray-500 mt-0.5" data-testid="playlist-duplicate-similarity">
                  {{ similarityLabel(candidate) }} similar · {{ candidate.shared_tracks }} of {{ candidate.union_tracks }} tracks in common
                </p>
              </div>
              <span
                :class="[
                  'shrink-0 px-2 py-0.5 rounded-full text-[10px] font-medium',
                  candidate.status === 'merged'
                    ? 'bg-emerald-100 dark:bg-emerald-500/10 text-emerald-700 dark:text-emerald-400'
                    : 'bg-amber-100 dark:bg-amber-500/10 text-amber-700 dark:text-amber-400',
                ]"
              >
                {{ candidate.status === 'merged' ? 'Merged' : 'Possible duplicate' }}
              </span>
            </div>

            <div class="grid grid-cols-2 gap-3 text-xs">
              <div class="p-3 rounded-lg bg-gray-50 dark:bg-surface-highlight" :data-testid="`playlist-duplicate-only-here-${candidate.other_playlist_id}`">
                <p class="font-semibold text-gray-700 dark:text-gray-300 mb-1">
                  Only in this playlist ({{ candidate.only_in_playlist.length }})
                </p>
                <ul class="space-y-0.5 text-gray-600 dark:text-gray-400">
                  <li v-for="track in candidate.only_in_playlist" :key="track.track_id" class="truncate">
                    {{ trackLabel(track) }}
                  </li>
                  <li v-if="!candidate.only_in_playlist.length">—</li>
                </ul>
              </div>
              <div class="p-3 rounded-lg bg-gray-50 dark:bg-surface-highlight" :data-testid="`playlist-duplicate-only-other-${candidate.other_playlist_id}`">
                <p class="font-semibold text-gray-700 dark:text-gray-300 mb-1">
                  Only in “{{ candidate.other_playlist_name }}” ({{ candidate.only_in_other.length }})
                </p>
                <ul class="space-y-0.5 text-gray-600 dark:text-gray-400">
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
                class="px-3 py-1.5 text-xs rounded-lg border border-gray-300 dark:border-border-dark text-gray-700 dark:text-gray-300 hover:bg-gray-100 dark:hover:bg-surface-highlight disabled:opacity-50"
                @click="emit('decide', candidate.other_playlist_id, 'dismiss')"
              >
                {{ candidate.status === 'merged' ? 'Separate' : 'Not a duplicate' }}
              </button>
              <button
                v-if="candidate.status !== 'merged'"
                type="button"
                :data-testid="`duplicate-merge-${candidate.other_playlist_id}`"
                :disabled="busy"
                class="px-3 py-1.5 text-xs rounded-lg bg-primary text-on-accent hover:bg-primary-hover disabled:opacity-50"
                @click="emit('decide', candidate.other_playlist_id, 'merge')"
              >
                Merge
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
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
</script>

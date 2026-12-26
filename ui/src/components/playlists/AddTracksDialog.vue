<template>
  <BaseModal
    :open="open"
    title="Add Tracks"
    :subtitle="playlistName"
    size="lg"
    close-label="Close"
    :persistent="busy"
    @close="emit('close')"
  >
    <div class="space-y-3" data-testid="add-tracks-dialog">
      <input
        v-model="query"
        type="search"
        class="form-field"
        placeholder="Search your library by title, artist or album..."
        aria-label="Search your library"
        data-testid="add-tracks-search"
        data-autofocus
      >

      <ErrorMessage v-if="error" variant="inline" title="Search failed" :message="error" />
      <SkeletonRows v-else-if="searching" :count="5" label="Searching…" />
      <p v-else-if="!query.trim()" class="text-xs text-ink-2">Type to search your library.</p>
      <p v-else-if="!results.length" class="text-xs text-ink-2" data-testid="add-tracks-empty">
        No tracks match “{{ query.trim() }}”.
      </p>
      <ul v-else class="max-h-80 overflow-y-auto custom-scrollbar divide-y divide-line">
        <li v-for="track in results" :key="track.id">
          <label class="flex items-center gap-3 py-2 cursor-pointer">
            <input
              type="checkbox"
              class="h-4 w-4 accent-accent shrink-0"
              :data-testid="`add-tracks-option-${track.id}`"
              :checked="selected.has(track.id)"
              @change="toggle(track.id)"
            >
            <span class="min-w-0">
              <span class="block text-sm text-ink truncate">{{ track.display_title || track.title }}</span>
              <span class="block text-xs text-ink-2 truncate">
                {{ track.artist_name || 'Unknown Artist' }} · {{ track.album_name || 'Unknown Album' }}
              </span>
            </span>
          </label>
        </li>
      </ul>
      <p v-if="total > results.length && !searching" class="text-xs text-ink-2">
        Showing the first {{ results.length }} of {{ total }}. Refine the search to see others.
      </p>
    </div>
    <template #footer>
      <button type="button" class="btn btn--secondary" :disabled="busy" @click="emit('close')">Cancel</button>
      <button
        type="button"
        class="btn btn--primary"
        data-testid="add-tracks-confirm"
        :disabled="busy || selected.size === 0"
        @click="emit('add', [...selected])"
      >
        {{ busy ? 'Adding…' : selected.size ? `Add ${selected.size} track${selected.size === 1 ? '' : 's'}` : 'Add tracks' }}
      </button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { searchTracks } from '@/api/library'
import type { LibraryTrack } from '@/api/types'

const SEARCH_DEBOUNCE_MS = 250
const SEARCH_LIMIT = 50

const props = defineProps<{ open: boolean; playlistName: string; busy?: boolean }>()
const emit = defineEmits<{
  (event: 'add', trackIds: number[]): void
  (event: 'close'): void
}>()

const query = ref('')
const results = ref<LibraryTrack[]>([])
const total = ref(0)
// La selección sobrevive a cambiar la búsqueda.
const selected = ref(new Set<number>())
const searching = ref(false)
const error = ref<string | null>(null)
let timer: ReturnType<typeof setTimeout> | null = null
let seq = 0

function toggle(trackId: number) {
  const next = new Set(selected.value)
  if (!next.delete(trackId)) next.add(trackId)
  selected.value = next
}

function reset() {
  seq += 1
  if (timer) clearTimeout(timer)
  results.value = []
  total.value = 0
  searching.value = false
  error.value = null
}

watch(query, value => {
  reset()
  const text = value.trim()
  if (!text) return
  searching.value = true
  const current = seq
  timer = setTimeout(async () => {
    try {
      const page = await searchTracks(text, 0, SEARCH_LIMIT)
      if (current !== seq) return
      results.value = page.tracks
      total.value = page.total
    } catch (failure) {
      if (current === seq) error.value = String(failure)
    } finally {
      if (current === seq) searching.value = false
    }
  }, SEARCH_DEBOUNCE_MS)
})

watch(() => props.open, open => {
  if (!open) return
  query.value = ''
  selected.value = new Set()
  reset()
})

onBeforeUnmount(reset)
</script>

<template>
  <button
    type="button"
    data-testid="nav-fullscreen-player"
    class="w-full flex items-center gap-2.5 px-2 rounded-lg text-ink-2 hover:bg-elevated hover:text-ink transition-colors group text-left"
    :class="[track ? 'py-1.5' : 'py-2.5', collapsed ? 'justify-center w-10 !px-0' : '']"
    :title="label"
    :aria-label="label"
    @click="emit('open')"
  >
    <template v-if="track">
      <TrackCover
        :src="track.coverUrl"
        :item-id="track.id"
        :alt="track.album ?? track.title"
        size-class="w-9 h-9 text-sm"
        rounded="rounded-lg"
        data-testid="nav-now-playing-cover"
        data-shared-element="now-playing-cover"
      />
      <span
        v-if="!collapsed"
        class="min-w-0 flex-1 flex flex-col leading-tight"
        data-testid="nav-now-playing-info"
      >
        <span class="text-[12px] font-semibold truncate text-ink" data-testid="nav-now-playing-title" data-shared-element="now-playing-title">{{ track.title }}</span>
        <span class="text-[11px] truncate text-ink-2" data-testid="nav-now-playing-artist" data-shared-element="now-playing-artist">{{ track.artist }}</span>
      </span>
    </template>
    <template v-else>
      <span class="material-symbols-outlined text-[20px] group-hover:text-accent transition-colors shrink-0">album</span>
      <span v-if="!collapsed" class="text-[13px] font-medium">Now Playing</span>
    </template>
  </button>
</template>

<script setup lang="ts">
/**
 * Botón «Now Playing» de la barra lateral (#799). Con algo sonando enseña la
 * carátula, el título y el artista (truncados); con la barra colapsada, solo
 * la carátula. Sin reproducción conserva el icono y el texto de siempre.
 */
import { computed } from 'vue'
import TrackCover from '../TrackCover.vue'
import type { PlayerTrack } from '../../composables/usePlayer'

const props = defineProps<{
  track: PlayerTrack | null
  collapsed: boolean
}>()
const emit = defineEmits<{ (e: 'open'): void }>()

const label = computed(() => {
  const track = props.track
  if (!track) return 'Now Playing'
  return track.artist ? `Now Playing: ${track.title} — ${track.artist}` : `Now Playing: ${track.title}`
})
</script>

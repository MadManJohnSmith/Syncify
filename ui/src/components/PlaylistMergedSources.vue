<script setup lang="ts">
/**
 * P-29: the playlists merged into one sidebar entry, listed under it so each
 * source stays reachable.
 */
import IconButton from '@/components/IconButton.vue'
import { ICONS } from '@/design/icons'
import { formatActionLabel } from '@/utils/actionLabel'
import { formatPlaylistServiceName, type PlaylistListItem } from '@/utils/playlistCatalog'

defineProps<{ sources: PlaylistListItem[]; selectedId: number | null }>()
const emit = defineEmits<{
  (event: 'select', playlist: PlaylistListItem): void
  (event: 'menu', mouse: MouseEvent, playlist: PlaylistListItem): void
}>()
</script>

<template>
  <ul class="ml-6 border-l border-line pl-2 space-y-1" aria-label="Merged sources">
    <li v-for="source in sources" :key="source.id" class="flex items-center gap-1">
      <button
        type="button"
        class="min-w-0 flex-1 rounded-lg border px-2 py-1 text-left text-xs target-min transition-colors"
        :class="selectedId === source.id ? 'bg-accent-soft border-accent/50' : 'border-transparent hover:bg-elevated'"
        :data-testid="`playlist-merged-source-${source.id}`"
        :aria-current="selectedId === source.id ? 'true' : undefined"
        @click="emit('select', source)"
        @contextmenu.prevent="emit('menu', $event, source)"
      >
        <span class="block truncate text-ink">{{ source.name }}</span>
        <span class="block truncate text-ink-2">
          {{ source.serviceKey ? formatPlaylistServiceName(source.serviceKey) : 'Local' }} · {{ source.track_count }} tracks
        </span>
      </button>
      <IconButton
        class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink"
        :label="formatActionLabel('Playlist options', source.name)"
        :icon="ICONS.nav.rowMenu"
        icon-size="sm"
        @click.stop="emit('menu', $event, source)"
      />
    </li>
  </ul>
</template>

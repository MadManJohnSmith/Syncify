<script setup lang="ts">
/** Corazón de pista, álbum o artista (C-39); el estado es el compartido. */
import { computed, ref, watch } from 'vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ICONS } from '@/design/icons'
import { ensureFavorite, favoriteState } from '@/composables/favoriteState'
import { useFavoriteToggle } from '@/composables/useFavoriteToggle'
import type { FavoriteKind } from '@/api/favorites'

const props = withDefaults(
  defineProps<{
    kind?: FavoriteKind
    id: number
    /** Para la etiqueta accesible y los avisos. */
    name: string
    /** Valor mientras el backend no contesta. */
    initial?: boolean
    size?: 'sm' | 'md'
  }>(),
  { kind: 'track', initial: undefined, size: 'md' },
)

const favorites = useFavoriteToggle()
const busy = ref(false)
const on = computed(() => favoriteState(props.kind, props.id) ?? props.initial ?? false)
const label = computed(() => (on.value ? `Remove ${props.name} from favorites` : `Add ${props.name} to favorites`))

watch(() => [props.kind, props.id] as const, ([kind, id]) => ensureFavorite(kind, id), { immediate: true })

async function toggle(): Promise<void> {
  if (busy.value) return
  busy.value = true
  try {
    await favorites.toggle(props.kind, props.id, props.name, on.value)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <!-- `id` 0: ítem de catálogo que aún no está en la biblioteca. -->
  <button
    v-if="id > 0"
    type="button"
    class="btn btn--ghost btn--compact target-min p-1 rounded-full shrink-0"
    :class="on ? 'text-heart' : 'text-ink-3 hover:text-heart'"
    :aria-pressed="on"
    :aria-label="label"
    :title="on ? 'Remove from favorites' : 'Add to favorites'"
    :disabled="busy"
    data-testid="favorite-button"
    @click.stop="toggle"
    @dblclick.stop
    @keydown.enter.stop
    @keydown.space.stop
  >
    <AppIcon :name="ICONS.nav.favorites" :size="size" :active="on" />
  </button>
</template>

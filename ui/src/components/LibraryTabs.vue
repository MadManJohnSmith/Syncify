<script setup lang="ts">
/**
 * LibraryTabs.vue — L03 (#100, spec #96): armazón de pestañas de la
 * biblioteca. Solo navegación: álbumes, artistas y duplicados apuntan a sus
 * vistas (L07, L08 y 107b/#447). El cambio de pestaña conserva los filtros
 * compatibles (`libraryTabQuery`) y descarta los que no aplican.
 */
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import { LIBRARY_TABS, libraryTabQuery, type LibraryTabId } from '@/composables/libraryUrlState'

defineOptions({ name: 'LibraryTabs' })

// `band`: pestañas compactas dentro de la cabecera en banda (Tinta, vista
// de pistas). `underline` es el armazón de siempre para las demás vistas.
const props = withDefaults(
  defineProps<{ current: LibraryTabId; variant?: 'underline' | 'band' }>(),
  { variant: 'underline' },
)

const route = useRoute()

const tabs = LIBRARY_TABS

function targetFor(tab: (typeof LIBRARY_TABS)[number]) {
  // La pestaña de pistas hace round-trip del query completo (es su propio
  // estado); las demás solo se llevan los filtros compatibles.
  const query = route?.query ?? {}
  return tab.id === 'tracks'
    ? { path: tab.path, query }
    : { path: tab.path, query: libraryTabQuery(tab.id, query) }
}

function isCurrent(tab: (typeof LIBRARY_TABS)[number]): boolean {
  return tab.id === props.current
}
</script>

<template>
  <nav
    v-if="props.variant === 'band'"
    class="library-tabs inline-flex items-center gap-1 p-1 rounded-[12px] bg-surface-2 border border-line shrink-0 max-w-full overflow-x-auto"
    data-testid="library-tabs"
    aria-label="Library sections"
  >
    <RouterLink
      v-for="tab in tabs"
      :key="tab.id"
      :to="targetFor(tab)"
      :data-testid="`library-tab-${tab.id}`"
      :aria-current="isCurrent(tab) ? 'page' : undefined"
      :class="[
        'h-8 px-3 rounded-[8px] text-sm flex items-center gap-1.5 whitespace-nowrap transition-colors border',
        isCurrent(tab)
          ? 'bg-surface border-accent/40 text-ink font-semibold'
          : 'border-transparent text-ink-2 hover:text-ink font-medium'
      ]"
    >
      <span v-if="isCurrent(tab)" class="w-1.5 h-1.5 rounded-full bg-accent" aria-hidden="true"></span>
      <span>{{ tab.label }}</span>
    </RouterLink>
  </nav>
  <nav v-else class="library-tabs px-8 flex items-center gap-1 border-b border-gray-200 dark:border-border-dark shrink-0" data-testid="library-tabs" aria-label="Library sections">
    <RouterLink
      v-for="tab in tabs"
      :key="tab.id"
      :to="targetFor(tab)"
      :data-testid="`library-tab-${tab.id}`"
      :aria-current="isCurrent(tab) ? 'page' : undefined"
      :class="[
        'px-3 py-2 text-sm font-semibold border-b-2 -mb-px transition-colors',
        isCurrent(tab)
          ? 'border-primary text-primary'
          : 'border-transparent text-text-secondary hover:text-ink'
      ]"
    >{{ tab.label }}</RouterLink>
  </nav>
</template>

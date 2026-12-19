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

const prefetchedTabs = new Set<LibraryTabId>()
const TAB_PREFETCHERS: Partial<Record<LibraryTabId, () => Promise<unknown>>> = {
  albums: () => import('@/views/LibraryAlbumsView.vue'),
  artists: () => import('@/views/LibraryArtistsView.vue'),
  duplicates: () => import('@/views/LibraryDuplicatesView.vue'),
}

function prefetchTab(tabId: LibraryTabId): void {
  if (prefetchedTabs.has(tabId)) return
  const load = TAB_PREFETCHERS[tabId]
  if (!load) return
  prefetchedTabs.add(tabId)
  void load().catch(() => {
    prefetchedTabs.delete(tabId)
  })
}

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
    class="library-tabs view-tabs"
    data-testid="library-tabs"
    aria-label="Library sections"
  >
    <RouterLink
      v-for="tab in tabs"
      :key="tab.id"
      :to="targetFor(tab)"
      :data-testid="`library-tab-${tab.id}`"
      :aria-current="isCurrent(tab) ? 'page' : undefined"
      class="view-tab"
      @pointerenter="prefetchTab(tab.id)"
      @focus="prefetchTab(tab.id)"
    >{{ tab.label }}</RouterLink>
  </nav>
  <nav v-else class="library-tabs px-8 flex items-center gap-1 border-b border-line shrink-0" data-testid="library-tabs" aria-label="Library sections">
    <RouterLink
      v-for="tab in tabs"
      :key="tab.id"
      :to="targetFor(tab)"
      :data-testid="`library-tab-${tab.id}`"
      :aria-current="isCurrent(tab) ? 'page' : undefined"
      :class="[
        'px-3 py-2 text-sm font-semibold border-b-2 -mb-px transition-colors',
        isCurrent(tab)
          ? 'border-accent text-accent'
          : 'border-transparent text-ink-2 hover:text-ink'
      ]"
      @pointerenter="prefetchTab(tab.id)"
      @focus="prefetchTab(tab.id)"
    >{{ tab.label }}</RouterLink>
  </nav>
</template>

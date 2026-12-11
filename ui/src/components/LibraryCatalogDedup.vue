<script setup lang="ts">
/**
 * LibraryCatalogDedup.vue — #815/#816: álbumes y artistas repetidos.
 *
 * «Find duplicates» pide la vista previa al backend (no escribe) y lista los
 * grupos con la evidencia; nada se fusiona sin confirmar, en conjunto o por
 * grupo. La detección vive en Rust: aquí no se agrupa nada.
 */
import { computed, ref } from 'vue'
import {
  applyLibraryDedup,
  previewLibraryDedup,
  type DedupAlbumGroup,
  type DedupArtistGroup,
  type LibraryDedupPreview,
} from '@/api/libraryDedup'

defineOptions({ name: 'LibraryCatalogDedup' })

/** Filas que se pintan por lista; «Merge all» aplica todas las propuestas. */
const VISIBLE_LIMIT = 100

const preview = ref<LibraryDedupPreview | null>(null)
const pending = ref<{ albums: DedupAlbumGroup[]; artists: DedupArtistGroup[] } | null>(null)
const busy = ref(false)
const error = ref<string | null>(null)
const notice = ref<string | null>(null)

const visibleAlbums = computed(() => preview.value?.albums.slice(0, VISIBLE_LIMIT) ?? [])
const visibleArtists = computed(() => preview.value?.artists.slice(0, VISIBLE_LIMIT) ?? [])
const total = computed(
  () => (preview.value?.albums.length ?? 0) + (preview.value?.artists.length ?? 0)
)

function basisLabel(basis: string): string {
  return basis === 'upc' ? 'Same UPC' : 'Same title, artist and track count'
}

async function find(): Promise<void> {
  if (busy.value) return
  busy.value = true
  error.value = null
  notice.value = null
  try {
    preview.value = await previewLibraryDedup()
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    busy.value = false
  }
}

async function confirm(): Promise<void> {
  const selected = pending.value
  if (!selected || busy.value) return
  busy.value = true
  error.value = null
  try {
    const applied = await applyLibraryDedup(
      selected.albums.map((group) => ({
        keepId: group.keep.id,
        mergeIds: group.merge.map((album) => album.id),
      })),
      selected.artists.map((group) => ({
        keepId: group.keep.id,
        mergeIds: group.merge.map((artist) => artist.id),
      }))
    )
    notice.value = `Merged ${applied.albumsMerged} albums and ${applied.artistsMerged} artists. Favorites, library memberships and tracks were kept.`
    pending.value = null
    preview.value = await previewLibraryDedup()
  } catch (e) {
    // La lista pudo cambiar bajo la vista previa: se vuelve a leer.
    const message = e instanceof Error ? e.message : String(e)
    pending.value = null
    try {
      preview.value = await previewLibraryDedup()
    } catch {
      preview.value = null
    }
    error.value = message
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <section
    class="rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark"
    data-testid="catalog-dedup"
  >
    <header class="flex flex-wrap items-center justify-between gap-3 px-5 py-4 border-b border-gray-100 dark:border-border-dark/50">
      <div>
        <h2 class="text-base font-semibold text-ink">Albums and artists</h2>
        <p class="text-xs text-text-secondary">
          The same album imported from several services, and artist names that only differ in
          dots or case. Nothing changes until you confirm.
        </p>
      </div>
      <button
        type="button"
        class="rounded-lg border border-gray-300 dark:border-border-dark px-3 py-1.5 text-xs font-semibold text-ink disabled:opacity-50"
        data-testid="catalog-dedup-find"
        :disabled="busy"
        @click="find"
      >{{ busy && !pending ? 'Searching…' : 'Find duplicates' }}</button>
    </header>

    <div v-if="error" class="select-text mx-5 mt-3 rounded-lg border border-red-300 bg-red-50 px-4 py-3 text-sm text-red-700" data-testid="catalog-dedup-error">
      {{ error }}
    </div>
    <div v-if="notice" class="mx-5 mt-3 rounded-lg border border-blue-300 bg-blue-50 px-4 py-3 text-sm text-blue-700" data-testid="catalog-dedup-notice">
      {{ notice }}
    </div>

    <div v-if="preview" class="px-5 py-4 space-y-4">
      <p v-if="!total" class="text-sm text-text-secondary" data-testid="catalog-dedup-empty">
        No repeated albums or artists.
      </p>
      <p v-if="preview.hiddenEmptyAlbums" class="text-xs text-text-secondary" data-testid="catalog-dedup-hidden">
        {{ preview.hiddenEmptyAlbums }} albums without tracks are not counted or listed.
      </p>

      <div v-if="total" class="flex justify-end">
        <button
          type="button"
          class="rounded-lg bg-primary px-3 py-1.5 text-xs font-semibold text-on-accent disabled:opacity-50"
          data-testid="catalog-dedup-all"
          :disabled="busy"
          @click="pending = { albums: preview.albums, artists: preview.artists }"
        >Merge all {{ total }}…</button>
      </div>

      <div v-if="preview.albums.length" data-testid="catalog-dedup-albums">
        <h3 class="text-sm font-semibold text-ink">Albums ({{ preview.albums.length }})</h3>
        <ul class="divide-y divide-gray-100 dark:divide-border-dark/40">
          <li
            v-for="group in visibleAlbums"
            :key="group.keep.id"
            class="flex flex-wrap items-start justify-between gap-3 py-3"
            data-testid="catalog-dedup-album"
          >
            <ul class="space-y-1 text-xs text-text-secondary">
              <li class="text-[11px] uppercase tracking-wide">{{ basisLabel(group.basis) }}</li>
              <li v-for="album in [group.keep, ...group.merge]" :key="album.id" data-testid="catalog-dedup-album-row">
                <span class="font-semibold text-ink">{{ album.id === group.keep.id ? 'Stays' : 'Merges in' }}:
                  {{ album.title }}</span>
                · {{ album.artist || 'Unknown artist' }} · {{ album.trackCount }} tracks
                <template v-if="album.isFavorite"> · favorite</template>
              </li>
            </ul>
            <button
              type="button"
              class="rounded-lg border border-gray-300 dark:border-border-dark px-3 py-1.5 text-xs font-semibold text-ink disabled:opacity-50"
              data-testid="catalog-dedup-album-one"
              :disabled="busy"
              @click="pending = { albums: [group], artists: [] }"
            >Merge…</button>
          </li>
        </ul>
        <p v-if="preview.albums.length > VISIBLE_LIMIT" class="text-xs text-text-secondary">
          Showing {{ VISIBLE_LIMIT }} of {{ preview.albums.length }}. «Merge all» covers every group.
        </p>
      </div>

      <div v-if="preview.artists.length" data-testid="catalog-dedup-artists">
        <h3 class="text-sm font-semibold text-ink">Artists ({{ preview.artists.length }})</h3>
        <ul class="divide-y divide-gray-100 dark:divide-border-dark/40">
          <li
            v-for="group in visibleArtists"
            :key="group.keep.id"
            class="flex flex-wrap items-start justify-between gap-3 py-3"
            data-testid="catalog-dedup-artist"
          >
            <ul class="space-y-1 text-xs text-text-secondary">
              <li v-for="artist in [group.keep, ...group.merge]" :key="artist.id" data-testid="catalog-dedup-artist-row">
                <span class="font-semibold text-ink">{{ artist.id === group.keep.id ? 'Stays' : 'Merges in' }}:
                  {{ artist.name }}</span>
                · {{ artist.trackCount }} tracks · {{ artist.albumCount }} albums
                <template v-if="artist.isFavorite"> · favorite</template>
              </li>
              <li data-testid="catalog-dedup-evidence">Evidence: {{ group.evidence.join('; ') }}</li>
            </ul>
            <button
              type="button"
              class="rounded-lg border border-gray-300 dark:border-border-dark px-3 py-1.5 text-xs font-semibold text-ink disabled:opacity-50"
              data-testid="catalog-dedup-artist-one"
              :disabled="busy"
              @click="pending = { albums: [], artists: [group] }"
            >Merge…</button>
          </li>
        </ul>
        <p v-if="preview.artists.length > VISIBLE_LIMIT" class="text-xs text-text-secondary">
          Showing {{ VISIBLE_LIMIT }} of {{ preview.artists.length }}. «Merge all» covers every group.
        </p>
      </div>
    </div>

    <div
      v-if="pending"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 px-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="catalog-dedup-confirm-title"
      data-testid="catalog-dedup-confirm"
    >
      <div class="w-full max-w-lg rounded-xl bg-white dark:bg-surface-dark p-6 space-y-4 shadow-xl">
        <h2 id="catalog-dedup-confirm-title" class="text-lg font-bold text-ink">
          Merge {{ pending.albums.length }} album groups and {{ pending.artists.length }} artist groups?
        </h2>
        <p class="text-xs text-text-secondary">
          Tracks, favorites, library memberships, credits and provider ids end up on the row that
          stays. Audio files are never deleted. Everything is merged together or not at all.
        </p>
        <div class="flex justify-end gap-2">
          <button
            type="button"
            class="rounded-lg border border-gray-300 dark:border-border-dark px-4 py-2 text-sm font-semibold text-ink"
            data-testid="catalog-dedup-cancel"
            :disabled="busy"
            @click="pending = null"
          >Cancel</button>
          <button
            type="button"
            class="rounded-lg bg-primary px-4 py-2 text-sm font-semibold text-on-accent disabled:opacity-50"
            data-testid="catalog-dedup-confirm-button"
            :disabled="busy"
            @click="confirm"
          >{{ busy ? 'Merging…' : 'Confirm merge' }}</button>
        </div>
      </div>
    </div>
  </section>
</template>

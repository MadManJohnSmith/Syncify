<template>
  <div class="flex flex-col h-full bg-background-light dark:bg-background-dark">
    <!-- Header with back navigation -->
    <header class="sticky top-0 z-10 bg-background-light/80 dark:bg-background-dark/80 backdrop-blur-lg border-b border-gray-200 dark:border-border-dark">
<div class="flex items-center gap-4 px-6 py-4">
        <button
          @click="goBack"
          class="p-2 hover:bg-gray-100 dark:hover:bg-surface-highlight rounded-lg transition-colors"
        >
          <span class="material-symbols-outlined text-gray-600 dark:text-gray-400">arrow_back</span>
        </button>
        <div>
          <h1 class="select-text text-xl font-semibold text-ink">{{ album?.title || 'Album' }}</h1>
          <p class="text-sm text-text-secondary">{{ album?.artist_name }}</p>
        </div>
      </div>
    </header>
    
    <!-- Main content -->
    <main class="flex-1 overflow-y-auto">
      <!-- Loading state -->
      <div v-if="isLoading" class="flex items-center justify-center h-64">
        <div class="flex items-center gap-3 text-text-secondary">
          <span class="material-symbols-outlined animate-spin">progress_activity</span>
          <span>Loading album...</span>
        </div>
      </div>
      
      <!-- Error state -->
      <div v-else-if="error" class="flex flex-col items-center justify-center h-64 text-center px-6">
        <span class="material-symbols-outlined text-4xl text-error mb-3">error</span>
        <h2 class="text-lg font-medium text-ink mb-1">Failed to load album</h2>
        <p class="select-text text-sm text-text-secondary mb-4">{{ error }}</p>
        <button @click="loadAlbum" class="px-4 py-2 bg-primary text-on-accent rounded-lg hover:bg-primary-hover transition-colors">
          Try Again
        </button>
      </div>
      
      <!-- Album content -->
      <div v-else-if="album" class="p-6 space-y-8">
        <!-- Album header -->
        <div ref="headerEl" class="flex gap-6">
          <TrackCover
            :src="album.cover_art_url"
            :item-id="album.id"
            :alt="album.title"
            size-class="w-48 h-48"
            rounded="rounded-xl"
            icon="album"
          />
          
          <!-- Album info -->
          <div class="select-text flex-1 flex flex-col justify-center">
            <span class="text-sm font-medium text-primary uppercase tracking-wide mb-1">Album</span>
            <h2 class="select-text text-3xl font-bold text-ink mb-2">{{ album.title }}</h2>
            <p class="text-lg text-gray-600 dark:text-gray-300 mb-4">{{ album.artist_name }}</p>
            
            <div class="flex items-center gap-4 text-sm text-text-secondary">
              <span v-if="album.release_year" class="flex items-center gap-1">
                <span class="material-symbols-outlined text-[16px]">calendar_month</span>
                {{ album.release_year }}
              </span>
              <span class="flex items-center gap-1">
                <span class="material-symbols-outlined text-[16px]">music_note</span>
                {{ album.track_count }} tracks
              </span>
              <span class="flex items-center gap-1">
                <span class="material-symbols-outlined text-[16px]">schedule</span>
                {{ formatDuration(album.total_duration_ms) }}
              </span>
              <span v-if="album.genre" class="px-2 py-0.5 bg-gray-100 dark:bg-surface-highlight rounded text-xs">
                {{ album.genre }}
              </span>
            </div>
            
            <!-- Actions -->
            <div class="flex gap-3 mt-4 items-center">
              <QualitySplitButton
                testid="album-download"
                button-class="flex items-center gap-2 px-4 py-2 bg-primary text-on-accent rounded-lg hover:bg-primary-hover transition-colors"
                @choose="downloadAlbum"
              >
                <span class="material-symbols-outlined text-[18px]">download</span>
                Download All
              </QualitySplitButton>
<button
                @click="playAlbum"
                class="flex items-center gap-2 px-4 py-2 border border-gray-300 dark:border-gray-600 rounded-lg hover:bg-gray-50 dark:hover:bg-surface-highlight transition-colors"
              >
                <span class="material-symbols-outlined text-[18px]">play_arrow</span>
                Play Album
              </button>
              <button 
                @click="handleToggleFavorite"
                class="p-2 border border-gray-300 dark:border-gray-600 rounded-lg hover:bg-gray-50 dark:hover:bg-surface-highlight transition-colors"
                :title="isFavorite ? 'Remove from favorites' : 'Add to favorites'"
              >
                <span 
                  class="material-symbols-outlined text-[20px]"
                  :class="isFavorite ? 'text-red-500 fill-current font-variation-fill' : 'text-gray-400'"
                >
                  favorite
                </span>
              </button>
            </div>
          </div>
        </div>
        
        <!-- Track list -->
        <section>
          <h3 class="text-lg font-semibold text-ink mb-4">Tracks</h3>
          
          <div v-if="!album.tracks || album.tracks.length === 0" class="text-center py-12 px-6 bg-white dark:bg-surface-dark rounded-xl border border-gray-200 dark:border-border-dark space-y-3">
            <span class="material-symbols-outlined text-4xl text-gray-400">album</span>
            <h4 class="text-base font-semibold text-ink">No tracks indexed for this album yet</h4>
            <p class="text-sm text-text-secondary max-w-md mx-auto">
              This album was imported from your library catalog, but its tracklist may still be synchronizing or expanding from the streaming provider.
            </p>
            <div class="pt-2 flex justify-center gap-3">
              <button @click="loadAlbum" class="px-4 py-2 bg-primary/10 text-primary hover:bg-primary/20 rounded-lg text-sm font-medium transition-colors flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px]">refresh</span>
                Refresh Album
              </button>
              <button @click="goBack" class="px-4 py-2 border border-gray-300 dark:border-gray-600 hover:bg-gray-50 dark:hover:bg-surface-highlight rounded-lg text-sm font-medium transition-colors text-text-secondary">
                Back to Library
              </button>
            </div>
          </div>
          
          <div v-else class="bg-white dark:bg-surface-dark rounded-xl border border-gray-200 dark:border-border-dark overflow-hidden">
            <div 
              v-for="(track, index) in album.tracks" 
              :key="track.id"
              class="flex items-center gap-4 px-4 py-3 hover:bg-gray-50 dark:hover:bg-surface-highlight transition-colors border-b border-gray-100 dark:border-gray-800 last:border-0 group"
            >
              <span class="w-8 text-center text-sm text-text-secondary">{{ index + 1 }}</span>
              <!-- All tracks share the album cover. -->
              <TrackCover
                :src="album.cover_art_url"
                :item-id="track.id"
                :alt="album.title"
                size-class="w-9 h-9"
              />
              <div class="flex-1 min-w-0">
                <p class="font-medium text-ink truncate">{{ track.title }}</p>
                <p class="text-sm text-text-secondary truncate">{{ track.artist_name }}</p>
              </div>
              <span class="text-sm text-text-secondary">{{ formatTrackDuration(track.duration_ms) }}</span>
              <button 
                @click="showMetadata(track.id)"
                class="p-2 hover:bg-gray-100 dark:hover:bg-surface-highlight/50 rounded-full transition-colors text-text-secondary hover:text-primary"
                title="Show Metadata"
              >
                <span class="material-symbols-outlined text-[18px]">edit_note</span>
              </button>
              <button
                @click="downloadTrack(track.id, track.title)" 
                class="p-2 hover:bg-gray-100 dark:hover:bg-surface-highlight/50 rounded-full transition-colors text-text-secondary hover:text-primary"
                title="Download Track"
              >
                <span class="material-symbols-outlined text-[18px]">download</span>
              </button>
            </div>
          </div>
        </section>
      </div>
    </main>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted, nextTick, watch } from 'vue'
import { landSharedElement, sharedCoverName } from '@/design/motion'
import { useRoute, useRouter } from 'vue-router'
import { getAlbum, toggleAlbumFavorite } from '@/api/library'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import type { JobQuality } from '@/utils/downloadQuality'
import { useToast } from '@/composables/useToast'
import { usePlayer } from '@/composables/usePlayer'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import TrackCover from '@/components/TrackCover.vue'
import type { AlbumDetail } from '@/api/types'

const route = useRoute()
const router = useRouter()
const toast = useToast()
const player = usePlayer()

const album = ref<AlbumDetail | null>(null)
const isLoading = ref(true)
const error = ref<string | null>(null)
const isFavorite = ref(false)

// Get album ID from route params
const albumId = Number(route.params.id)

async function downloadAlbum(quality?: JobQuality) {
  if (!album.value?.tracks || album.value.tracks.length === 0) return
  const trackIds = album.value.tracks.map(t => t.id)
  try {
    const res = await enqueueDownloads({
      target: 'tracks',
      trackIds,
      allowFallback: true,
      jobKind: 'album',
      ...(quality ? { qualityPreference: quality } : {}),
    })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Nothing queued', refusal)
    else toast.success('Queued for download', `${res.enqueued} tracks from ${album.value.title}`)
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'One or more tracks have no available streaming provider source.')
    } else {
      toast.error('Failed to queue download', errStr)
    }
  }
}

async function playAlbum() {
  if (!album.value?.tracks || album.value.tracks.length === 0) return
  const cover = album.value.cover_art_url || null
  const toPlayerTrack = (t: { id: number; title: string }) => ({
    id: t.id,
    title: t.title,
    artist: album.value?.artist_name || 'Unknown Artist',
    album: album.value?.title || null,
    coverUrl: cover,
  })

  try {
    // Phase 1: play the first track and queue the rest IN ORDER (playNext
    // inserts at the front; the previous chaining reversed the tracklist).
    await player.replaceQueueAndPlay(album.value.tracks.map(toPlayerTrack))
    toast.success('Playing album', `${album.value.title} · ${album.value.tracks.length} tracks queued`)
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'One or more tracks have no available streaming provider source.')
    } else {
      toast.error('Failed to queue tracks', errStr)
    }
  }
}

function showMetadata(trackId: number) {
  router.push({ path: '/metadata', query: { trackId: String(trackId) } })
}

async function downloadTrack(trackId: number, title: string) {
  try {
    const res = await enqueueDownloads({ target: 'tracks', trackIds: [trackId], allowFallback: true })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Not queued', `${title}: ${refusal}`)
    else toast.success('Queued for download', title)
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', `Track "${title}" has no available streaming provider source.`)
    } else {
      toast.error('Failed to queue download', errStr)
    }
  }
}

async function handleToggleFavorite() {
  const previousState = isFavorite.value
  isFavorite.value = !previousState
  try {
    const newState = await toggleAlbumFavorite(albumId)
    isFavorite.value = newState
  } catch (err) {
    isFavorite.value = previousState
    console.error('Failed to toggle album favorite:', err)
  }
}

function goBack() {
  router.back()
}

function formatDuration(ms: number | undefined): string {
  if (!ms) return '0 min'
  const totalSeconds = Math.floor(ms / 1000)
  const hours = Math.floor(totalSeconds / 3600)
  const minutes = Math.floor((totalSeconds % 3600) / 60)
  
  if (hours > 0) {
    return `${hours}h ${minutes}m`
  }
  return `${minutes} min`
}

function formatTrackDuration(ms: number | null): string {
  if (!ms) return '0:00'
  const totalSeconds = Math.floor(ms / 1000)
  const minutes = Math.floor(totalSeconds / 60)
  const seconds = totalSeconds % 60
  return `${minutes}:${seconds.toString().padStart(2, '0')}`
}

async function loadAlbum() {
  isLoading.value = true
  error.value = null
  
  if (isNaN(albumId) || albumId === 0) {
    error.value = "Invalid album ID"
    isLoading.value = false
    return
  }

  try {
    const result = await getAlbum(albumId)
    if (result) {
      album.value = result
    } else {
      error.value = 'Failed to load album'
    }
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Failed to load album'
    console.error('Failed to load album:', e)
  } finally {
    isLoading.value = false
  }
}

// La portada de la tarjeta pulsada aterriza en la cabecera al cargar.
const headerEl = ref<HTMLElement | null>(null)
watch(album, async (value, previous) => {
  if (!value || previous?.id === value.id) return
  await nextTick()
  void landSharedElement(sharedCoverName.album(value.id), headerEl.value?.querySelector<HTMLElement>('.track-cover'))
})

const eventBus = useEventBus()

onMounted(() => {
  loadAlbum()
  
  // Auto-refresh album if sync/import completes
  eventBus.on(TauriEvents.SYNC_COMPLETE, () => {
    loadAlbum()
  })
  eventBus.on(TauriEvents.IMPORT_COMPLETE, () => {
    loadAlbum()
  })
  eventBus.on(TauriEvents.SYNC_PROGRESS, (e: any) => {
    if (e?.status === 'completed' || e?.status === 'complete') {
      loadAlbum()
    }
  })
})
</script>

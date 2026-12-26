<template>
  <BaseModal
    :open="modelValue"
    :title="scope === 'library' ? 'Download your library' : 'Download favorite tracks'"
    :subtitle="scope === 'library'
      ? 'Every track in your library that is not downloaded yet, in your Settings quality.'
      : 'Your favorite tracks that are not downloaded yet, in your Settings quality.'"
    :icon="ICONS.action.download"
    size="lg"
    data-testid="bulk-download-dialog"
    @close="close"
  >
    <div class="space-y-4">
      <ErrorMessage
        v-if="error"
        variant="inline"
        :title="error"
        secondary-label="Dismiss"
        @secondary="error = null"
      />

      <div v-if="phase === 'preparing'" class="flex items-center gap-2 text-sm text-ink-2" data-testid="bulk-download-preparing">
        <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
        <span>{{ preparingLabel }}</span>
      </div>

      <template v-else-if="phase === 'ready'">
        <div class="rounded-xl border border-line bg-surface p-4 space-y-1" data-testid="bulk-download-summary">
          <p class="text-sm font-semibold text-ink">
            <template v-if="missingCount > 0">
              {{ missingCount.toLocaleString() }} {{ missingCount === 1 ? 'track' : 'tracks' }} to download · about {{ formatSizeMb(sizeMb) }}
            </template>
            <template v-else>Nothing to download: you already have all of them.</template>
          </p>
          <p class="text-xs text-ink-2" data-testid="bulk-download-already">
            {{ alreadyCount.toLocaleString() }} already downloaded{{ alreadyCount > 0 ? ' are skipped' : '' }}. Quality: {{ qualityLabel }}.
          </p>
        </div>

        <div v-if="syncWarnings.length > 0" class="notice-banner" data-testid="bulk-download-sync-warning">
          <AppIcon :name="ICONS.status.warning" size="md" />
          <p>Could not sync favorites from {{ syncWarnings.join(', ') }} first. The list uses what Syncify already had.</p>
        </div>

        <div v-if="notEnoughSpace" class="notice-banner is-warn" data-testid="bulk-download-space-warning">
          <AppIcon :name="ICONS.status.warning" size="md" />
          <p>
            This may not fit: about {{ formatSizeMb(totalSizeMb) }} needed and {{ formatBytes(freeBytes) }} free in {{ freePath || 'the download folder' }}.
          </p>
        </div>

        <section v-if="scope === 'favorites' && playlists.length > 0" class="space-y-2" data-testid="bulk-download-playlists">
          <h3 class="text-sm font-semibold text-ink">Also download these playlists in full</h3>
          <p class="text-xs text-ink-2">They contain at least one of your favorite tracks. Each one gets its playlist file when it finishes.</p>
          <ul class="max-h-56 overflow-y-auto rounded-xl border border-line divide-y divide-line/60">
            <li v-for="p in playlists" :key="p.playlistId">
              <label class="flex items-center gap-3 px-3 py-2 cursor-pointer hover:bg-elevated">
                <input
                  v-model="selectedPlaylists"
                  type="checkbox"
                  :value="p.playlistId"
                  :data-testid="`bulk-download-playlist-${p.playlistId}`"
                />
                <span class="flex-1 min-w-0 truncate text-sm text-ink">{{ p.name }}</span>
                <span class="text-xs text-ink-2 shrink-0">
                  {{ p.missingTracks }} of {{ p.trackCount }} missing · {{ p.favoriteTracks }} {{ p.favoriteTracks === 1 ? 'favorite' : 'favorites' }}
                </span>
              </label>
            </li>
          </ul>
        </section>

        <label v-if="scope === 'favorites'" class="flex items-start gap-2 text-sm text-ink cursor-pointer">
          <input
            v-model="autoDownload"
            type="checkbox"
            class="mt-0.5"
            data-testid="bulk-download-auto"
            @change="saveAutoDownload"
          />
          <span>
            Download new favorites automatically
            <span class="block text-xs text-ink-2">After each favorites sync, Syncify queues the new favorite tracks that are missing.</span>
          </span>
        </label>
      </template>
    </div>

    <template #footer>
      <button
        type="button"
        class="btn btn--ghost btn--compact mr-auto"
        data-testid="bulk-download-advanced"
        title="The technical job form: source, destination, account, limit and priority"
        @click="openAdvanced"
      >
        Advanced job…
      </button>
      <button type="button" class="btn btn--secondary" @click="close">Cancel</button>
      <button
        type="button"
        class="btn btn--primary"
        data-testid="bulk-download-start"
        :disabled="phase !== 'ready' || isStarting || (missingCount === 0 && selectedPlaylists.length === 0)"
        @click="start"
      >
        <AppIcon :name="isStarting ? ICONS.status.loading : ICONS.nav.downloads" size="sm" :class="{ 'animate-spin': isStarting }" />
        <span>{{ startLabel }}</span>
      </button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
/**
 * Descarga masiva real (decisión del 2026-12-25, docs/features/download-pipeline.md):
 * un mismo flujo para «canciones favoritas» y «biblioteca completa». Sincroniza
 * antes (favoritas), dice cuántas faltan, cuántas ya están y cuánto pesan,
 * avisa si no cabe en el disco y, con favoritas, ofrece bajar completas las
 * playlists que las contienen (ninguna marcada). El formulario técnico queda
 * detrás de «Advanced job…».
 */
import { computed, ref, watch } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import { ICONS } from '@/design/icons'
import {
  estimateDownloadJob,
  getAutoDownloadNewFavorites,
  getDownloadFreeSpace,
  getFavoriteTrackPlaylists,
  setAutoDownloadNewFavorites,
  type DownloadJobRequest,
  type FavoritePlaylistOption,
} from '@/api/downloadJobs'
import { enqueueDownloads, isAlreadyQueued } from '@/api/downloadEnqueue'
import { syncFavorites } from '@/api/library'
import { getAccounts } from '@/api/accounts'
import { getGlobalMaxQuality } from '@/api/settings'
import { qualityName, type JobQuality } from '@/utils/downloadQuality'
import { formatServiceName } from '@/composables/useGlobalTasks'
import { useToast } from '@/composables/useToast'

const props = defineProps<{
  modelValue: boolean
  scope: 'favorites' | 'library'
  /** Calidad elegida en el botón partido; sin ella, la de Ajustes. */
  initialQuality?: JobQuality
}>()
const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'advanced'): void
  (e: 'started', jobIds: number[]): void
}>()

/** Servicios con sync de favoritos (favorites.rs). */
const FAVORITES_SYNC_SERVICES = new Set(['tidal', 'qobuz', 'spotify', 'deezer', 'soundcloud', 'apple_music'])
/** Margen sobre el peso estimado antes de avisar de que no cabe. */
const SPACE_MARGIN = 1.1

const toast = useToast()
const phase = ref<'idle' | 'preparing' | 'ready'>('idle')
const preparingLabel = ref('Checking what is missing…')
const error = ref<string | null>(null)
const missingCount = ref(0)
const alreadyCount = ref(0)
const sizeMb = ref(0)
const freeBytes = ref(0)
const freePath = ref('')
const ceiling = ref<string>('any')
const playlists = ref<FavoritePlaylistOption[]>([])
const selectedPlaylists = ref<number[]>([])
const syncWarnings = ref<string[]>([])
const autoDownload = ref(false)
const isStarting = ref(false)
let prepareSeq = 0

const qualityLabel = computed(() => {
  if (props.initialQuality) return qualityName(props.initialQuality)
  return ceiling.value && ceiling.value !== 'any' ? `${qualityName(ceiling.value)} (Settings)` : 'best available (Settings)'
})

/** Lo que bajan las playlists elegidas, además de las favoritas (puede solaparse). */
const playlistMissing = computed(() =>
  playlists.value
    .filter((p) => selectedPlaylists.value.includes(p.playlistId))
    .reduce((sum, p) => sum + p.missingTracks, 0),
)
const totalSizeMb = computed(() => {
  if (missingCount.value === 0) return 0
  return sizeMb.value + (sizeMb.value / missingCount.value) * playlistMissing.value
})
const notEnoughSpace = computed(() =>
  freeBytes.value > 0 && totalSizeMb.value * 1024 * 1024 * SPACE_MARGIN > freeBytes.value,
)
const startLabel = computed(() => {
  if (isStarting.value) return 'Starting…'
  if (notEnoughSpace.value) return 'Download anyway'
  const extra = selectedPlaylists.value.length
  if (extra > 0) return `Download (${extra} ${extra === 1 ? 'playlist' : 'playlists'} too)`
  return 'Download'
})

function baseRequest(skipDownloaded: boolean, forEstimate = false): DownloadJobRequest {
  const quality = props.initialQuality ?? (forEstimate && ceiling.value !== 'any' ? ceiling.value : undefined)
  if (props.scope === 'library') {
    return {
      kind: 'selection',
      label: 'Whole library',
      qualityPreference: quality,
      allowFallback: true,
      priority: 50,
      filter: { scope: 'library', skipDownloaded },
    }
  }
  return {
    kind: 'favorites',
    label: 'Favorite tracks',
    qualityPreference: quality,
    allowFallback: true,
    priority: 50,
    filter: { itemType: 'tracks', skipDownloaded },
  }
}

async function syncFavoritesFirst(seq: number): Promise<void> {
  preparingLabel.value = 'Syncing your favorites…'
  const accounts = (await getAccounts()).filter(
    (a) => a.is_active && FAVORITES_SYNC_SERVICES.has(a.service_name.toLowerCase()),
  )
  const failed: string[] = []
  for (const account of accounts) {
    if (seq !== prepareSeq) return
    try {
      await syncFavorites(account.service_name, 'tracks', account.id)
    } catch {
      failed.push(account.display_name || formatServiceName(account.service_name))
    }
  }
  syncWarnings.value = failed
}

async function prepare(): Promise<void> {
  const seq = ++prepareSeq
  phase.value = 'preparing'
  error.value = null
  syncWarnings.value = []
  selectedPlaylists.value = []
  playlists.value = []
  try {
    ceiling.value = (await getGlobalMaxQuality()) || 'any'
    if (props.scope === 'favorites') await syncFavoritesFirst(seq)
    if (seq !== prepareSeq) return
    preparingLabel.value = 'Checking what is missing…'
    const [missing, all, space, lists, auto] = await Promise.all([
      estimateDownloadJob(baseRequest(true, true)),
      estimateDownloadJob(baseRequest(false, true)),
      getDownloadFreeSpace().catch(() => ({ path: '', availableBytes: 0 })),
      props.scope === 'favorites' ? getFavoriteTrackPlaylists() : Promise.resolve([]),
      props.scope === 'favorites' ? getAutoDownloadNewFavorites().catch(() => false) : Promise.resolve(false),
    ])
    if (seq !== prepareSeq) return
    missingCount.value = missing.total
    alreadyCount.value = Math.max(0, all.total - missing.total)
    sizeMb.value = missing.estimatedSizeMb
    freeBytes.value = space.availableBytes
    freePath.value = space.path
    playlists.value = lists
    autoDownload.value = auto
    phase.value = 'ready'
  } catch (e) {
    if (seq !== prepareSeq) return
    error.value = e instanceof Error ? e.message : String(e)
    phase.value = 'idle'
  }
}

async function saveAutoDownload(): Promise<void> {
  try {
    autoDownload.value = await setAutoDownloadNewFavorites(autoDownload.value)
  } catch (e) {
    autoDownload.value = !autoDownload.value
    toast.error('Could not save the setting', e instanceof Error ? e.message : String(e))
  }
}

async function createJob(request: DownloadJobRequest): Promise<number | null> {
  try {
    const created = await enqueueDownloads({ target: 'job', request })
    return created.jobId
  } catch (e) {
    if (isAlreadyQueued(e)) return null
    throw e
  }
}

async function start(): Promise<void> {
  if (isStarting.value) return
  isStarting.value = true
  const jobIds: number[] = []
  try {
    if (missingCount.value > 0) {
      const id = await createJob(baseRequest(true))
      if (id !== null) jobIds.push(id)
    }
    for (const playlistId of selectedPlaylists.value) {
      const p = playlists.value.find((x) => x.playlistId === playlistId)
      const id = await createJob({
        kind: 'playlist',
        label: p?.name,
        qualityPreference: props.initialQuality,
        allowFallback: true,
        priority: 50,
        filter: { playlistId, skipDownloaded: true },
      })
      if (id !== null) jobIds.push(id)
    }
    if (jobIds.length === 0) {
      toast.info('Already in the queue', 'Everything this asks for is already queued or downloading.')
    } else {
      const what = props.scope === 'library' ? 'your library' : 'your favorite tracks'
      const lists = selectedPlaylists.value.length
      toast.success(
        'Download started',
        `${missingCount.value.toLocaleString()} tracks from ${what}${lists > 0 ? ` and ${lists} ${lists === 1 ? 'playlist' : 'playlists'}` : ''} are being queued.`,
      )
    }
    emit('started', jobIds)
    close()
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    isStarting.value = false
  }
}

function close(): void {
  prepareSeq++
  phase.value = 'idle'
  emit('update:modelValue', false)
}

function openAdvanced(): void {
  close()
  emit('advanced')
}

function formatSizeMb(mb: number): string {
  if (!mb || mb <= 0) return '0 MB'
  if (mb >= 1024) return `${(mb / 1024).toFixed(1)} GB`
  return `${Math.round(mb)} MB`
}

function formatBytes(bytes: number): string {
  return formatSizeMb(bytes / (1024 * 1024))
}

watch(
  () => props.modelValue,
  (open) => {
    if (open) void prepare()
  },
  { immediate: true },
)
</script>

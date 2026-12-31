<template>
  <div class="space-y-8">
    <section id="lyrics-sources" class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Lyrics Sources (Priority Order)</h3>
      <p class="text-sm text-ink-2">Manual search and automatic fetch try enabled sources in this order, subject to minimum sync level and language. Drag a row, or use its arrow buttons, to reorder.</p>
      <div v-if="lyricsSettings.isLoading.value" class="flex items-center gap-2 text-ink-2">
        <span class="material-symbols-outlined animate-spin text-[18px]">progress_activity</span>
        <span class="text-sm">Loading lyrics providers...</span>
      </div>
<div v-else class="space-y-2">
        <DraggableItem
          v-for="(provider, i) in lyricsSettings.orderedProviders.value"
          :key="provider.provider_id"
          :text="provider.provider_name"
          :subtitle="`${provider.sync_level}-level sync`"
          :index="i + 1"
          :total="lyricsSettings.orderedProviders.value.length"
          @drag-start="handleDragStart"
          @reorder="handleDragReorder"
          @move-up="lyricsSettings.moveProviderUp(provider.provider_id)"
          @move-down="lyricsSettings.moveProviderDown(provider.provider_id)"
        >
          <template #leading>
            <ServiceLogo :service="provider.provider_id" size="md" />
          </template>
          <template #actions>
            <button
              type="button"
              :aria-label="provider.enabled ? `Disable ${provider.provider_name}` : `Enable ${provider.provider_name}`"
              @click.stop="lyricsSettings.toggleProvider(provider.provider_id)"
              class="inline-flex h-8 w-8 items-center justify-center rounded hover:bg-elevated transition-colors"
            >
              <span class="material-symbols-outlined text-[18px]" :class="provider.enabled ? 'text-ok' : 'text-ink-3'">
                {{ provider.enabled ? 'toggle_on' : 'toggle_off' }}
              </span>
            </button>
          </template>
        </DraggableItem>
      </div>
    </section>

    <section id="lyrics-preferences" class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Lyrics Preferences</h3>
      <div class="space-y-4">
        <div>
          <label :for="`${formId}-min-sync-level`" class="block text-sm font-medium text-ink mb-2">Minimum sync level</label>
          <select 
            :id="`${formId}-min-sync-level`"
            :value="lyricsSettings.config.min_sync_level"
            @change="lyricsSettings.updateConfigField('min_sync_level', getEventValue($event))"
            class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-ink text-sm"
          >
            <option v-for="opt in lyricsSettings.syncLevelOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
          </select>
        </div>
        <div>
          <label :for="`${formId}-preferred-language`" class="block text-sm font-medium text-ink mb-2">Preferred language</label>
          <select 
            :id="`${formId}-preferred-language`"
            :value="lyricsSettings.config.preferred_language"
            @change="lyricsSettings.updateConfigField('preferred_language', getEventValue($event))"
            class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-ink text-sm"
          >
            <option v-for="opt in lyricsSettings.languageOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
          </select>
        </div>
      </div>
    </section>
    
    <section id="lyrics-storage" class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Lyrics Storage</h3>
      <div>
        <label :for="`${formId}-storage-format`" class="block text-sm font-medium text-ink mb-2">Storage format</label>
        <p :id="`${formId}-storage-format-help`" class="text-xs text-ink-2 mb-2" data-testid="storage-format-help">
          What is written to the audio files when lyrics are downloaded, fetched or saved.
          With LRC, downloads write the .lrc file and the tags; fetching or saving writes the .lrc file.
          The database always keeps a copy. The Embed and Import actions are not affected.
        </p>
        <select 
          :id="`${formId}-storage-format`"
          :aria-describedby="`${formId}-storage-format-help`"
          :value="lyricsSettings.config.storage_format"
          @change="lyricsSettings.updateConfigField('storage_format', getEventValue($event))"
          class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-ink text-sm"
        >
          <option v-for="opt in lyricsSettings.storageFormatOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
        </select>
      </div>
      
      <BaseToggle
        title="Auto-fetch lyrics on import"
        subtitle="Searches lyrics, newest tracks first, for every library track that has never been searched, in the background while the app is open."
        :checked="lyricsSettings.config.auto_fetch_on_import"
        test-id="toggle-auto-fetch-lyrics"
        @click="toggleAutoFetchLyrics"
      />
      <p
        v-if="sweepRemaining > 0 && (lyricsSettings.config.auto_fetch_on_import || lyricsSettings.config.retry_failed)"
        class="text-xs text-ink-2"
        role="status"
        data-testid="lyrics-sweep-progress"
      >
        Background lyrics search: {{ sweepRemaining }} {{ sweepRemaining === 1 ? 'track' : 'tracks' }} left.
      </p>
    </section>

    <section id="lyrics-tidal" class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line flex items-center gap-2"><ServiceLogo service="tidal" size="md" />Tidal</h3>
      <BaseToggle
        title="Use Tidal's own lyrics when downloading from Tidal"
        subtitle="Asks Tidal for the track's lyrics with the connected Tidal account. They compete with the sources above and win only with a finer sync level (Tidal documents line-level sync). Not a prioritised source: it has no place in the list."
        :checked="lyricsSettings.config.tidal_native_enabled !== false"
        test-id="toggle-tidal-native-lyrics"
        @click="toggleTidalNative"
      />
    </section>

    <section id="lyrics-retry" class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Retry Behavior</h3>
      <BaseToggle
        title="Retry failed lookups"
        subtitle="Retries tracks with no lyrics once their last failed lookup is older than the retry frequency, in the background while the app is open."
        :checked="lyricsSettings.config.retry_failed"
        test-id="toggle-retry-failed"
        @click="toggleRetryFailed"
      />
      
      <div v-if="lyricsSettings.config.retry_failed">
        <label :for="`${formId}-retry-frequency`" class="block text-sm font-medium text-ink mb-2">Retry frequency</label>
        <select 
          :id="`${formId}-retry-frequency`"
          :value="lyricsSettings.config.retry_frequency"
          @change="lyricsSettings.updateConfigField('retry_frequency', getEventValue($event))"
          class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-ink text-sm"
        >
          <option v-for="opt in lyricsSettings.retryFrequencyOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
        </select>
      </div>
    </section>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { nextFormId } from '@/utils/formId'

const formId = nextFormId('settings-lyrics')
import { TauriEvents } from '@/api/tauri'
import { useLyricsSettings } from '@/composables/useLyricsSettings'
import DraggableItem from '@/components/settings/DraggableItem.vue'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'

const getEventValue = (e: any) => e.target?.value || ''

const lyricsSettings = useLyricsSettings()

const draggingIndex = ref<number | null>(null)

const sweepRemaining = ref(0)
let unlistenSweep: UnlistenFn | null = null
let unmounted = false

async function listenToSweep() {
  const unlisten = await listen<{ running: boolean; remaining: number }>(
    TauriEvents.LYRICS_SWEEP_PROGRESS,
    (event) => {
      sweepRemaining.value = event.payload.remaining
    }
  )
  if (unmounted) unlisten()
  else unlistenSweep = unlisten
}

onBeforeUnmount(() => {
  unmounted = true
  unlistenSweep?.()
})

function handleDragStart(fromIndex: number) {
  draggingIndex.value = fromIndex
}

async function handleDragReorder(toIndex: number) {
  const fromIndex = draggingIndex.value
  draggingIndex.value = null
  if (fromIndex === null || fromIndex === toIndex) return
  const ordered = [...lyricsSettings.orderedProviders.value]
  if (fromIndex < 0 || fromIndex >= ordered.length) return
  if (toIndex < 0 || toIndex >= ordered.length) return
  const [moved] = ordered.splice(fromIndex, 1)
  ordered.splice(toIndex, 0, moved)
  await lyricsSettings.reorderProviders(ordered.map(p => p.provider_id))
}

async function toggleAutoFetchLyrics() {
  lyricsSettings.config.auto_fetch_on_import = !lyricsSettings.config.auto_fetch_on_import
  await lyricsSettings.saveConfig()
}

async function toggleTidalNative() {
  lyricsSettings.config.tidal_native_enabled = lyricsSettings.config.tidal_native_enabled === false
  await lyricsSettings.saveConfig()
}

async function toggleRetryFailed() {
  lyricsSettings.config.retry_failed = !lyricsSettings.config.retry_failed
  await lyricsSettings.saveConfig()
}

onMounted(async () => {
  await listenToSweep()
  if (!lyricsSettings.orderedProviders.value || lyricsSettings.orderedProviders.value.length === 0) {
    await lyricsSettings.loadSettings()
  }
})
</script>

<template>
  <section id="downloads-silence" class="space-y-4" data-testid="silence-trim">
    <h3 class="text-lg font-semibold text-ink">Silence in downloads</h3>
    <BaseToggle
      title="Remove digital silence"
      subtitle="Off, songs are saved exactly as the service delivers them. On, new FLAC downloads lose only the completely silent part at the start and end, never fades or quiet passages, and synced lyrics move to match."
      :checked="enabled"
      :disabled="busy"
      test-id="trim-digital-silence"
      @click="toggle"
    />

    <div class="space-y-2">
      <h4 class="text-sm font-medium text-ink">Songs trimmed before</h4>
      <p class="text-xs text-ink-2">
        Earlier versions of Syncify trimmed every FLAC download and could cut a quiet start or ending.
        Syncify can look for those songs and download them again when you ask.
        A trimmed ending is recognized only when the song is also shorter than its catalog length, so some may not be found.
      </p>
      <button
        type="button"
        class="btn btn--secondary"
        data-testid="trimmed-find"
        :disabled="busy"
        @click="find"
      >{{ searching ? 'Checking your downloads…' : 'Find trimmed songs' }}</button>
    </div>

    <div v-if="found" class="space-y-2" role="status" data-testid="trimmed-result">
      <p class="text-sm text-ink">{{ count ? `${songs(count)} trimmed.` : 'No trimmed songs found.' }}</p>
      <p v-if="found.unreadable" class="text-xs text-ink-2">
        {{ found.unreadable === 1 ? '1 file could not be read' : `${found.unreadable.toLocaleString('en')} files could not be read` }}, so Syncify can't tell if they were trimmed.
      </p>
      <template v-if="count">
        <ul class="max-h-60 overflow-y-auto divide-y divide-line">
          <li v-for="item in found.listed" :key="item.trackId" class="py-2 flex justify-between gap-4 text-sm">
            <span class="min-w-0 truncate text-ink">{{ item.artist ? `${item.artist} - ${item.title}` : item.title }}</span>
            <span class="shrink-0 text-ink-2">{{ (item.missingMs / 1000).toFixed(1) }} s missing</span>
          </li>
        </ul>
        <p v-if="unlisted > 0" class="text-xs text-ink-2">And {{ unlisted.toLocaleString('en') }} more.</p>
        <button
          type="button"
          class="btn btn--primary"
          data-testid="trimmed-again"
          :disabled="busy"
          @click="downloadAgain"
        >Download again</button>
      </template>
    </div>

    <ErrorMessage v-if="failure" variant="inline" :title="failure.title" :message="failure.message" />
  </section>
</template>

<script setup lang="ts">
/** ADR-0030: el audio se guarda como llega; recortar y reparar lo pide el usuario. */
import { computed, onMounted, ref } from 'vue'
import BaseToggle from './BaseToggle.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import { enqueueDownloads } from '@/api/downloadEnqueue'
import { settingsApi } from '@/api/settings'
import { findTrimmedDownloads, type TrimmedDownloads } from '@/api/trimmedDownloads'
import { formatActionError } from '@/composables/useActionError'
import { useDialog, useToast } from '@/composables/useToast'

const SETTING = 'dl_trim_digital_silence'

const toast = useToast()
const dialog = useDialog()

const enabled = ref(false)
const found = ref<TrimmedDownloads | null>(null)
const busy = ref(false)
const searching = ref(false)
const failure = ref<{ title: string; message: string } | null>(null)

const count = computed(() => found.value?.trackIds.length ?? 0)
const unlisted = computed(() => count.value - (found.value?.listed.length ?? 0))

function songs(total: number): string {
  return total === 1 ? '1 song was' : `${total.toLocaleString('en')} songs were`
}

async function run(title: string, action: () => Promise<void>) {
  busy.value = true
  failure.value = null
  try {
    await action()
  } catch (error) {
    failure.value = { title, message: formatActionError(error) }
  } finally {
    busy.value = false
  }
}

async function toggle() {
  const next = !enabled.value
  await run('Could not save the setting', async () => {
    await settingsApi.saveSetting(SETTING, String(next))
    enabled.value = next
    // La lista depende del ajuste.
    found.value = null
  })
}

async function find() {
  searching.value = true
  await run('Could not check your downloads', async () => {
    found.value = await findTrimmedDownloads()
  })
  searching.value = false
}

async function downloadAgain() {
  const trackIds = found.value?.trackIds ?? []
  const confirmed = await dialog.confirm(
    `${trackIds.length === 1 ? '1 song' : `${trackIds.length.toLocaleString('en')} songs`} will be downloaded with your current quality settings. Each current file stays in place until its new one passes verification. Playlists, favorites and lyrics you edited are kept.`,
    { title: 'Download again?', confirmLabel: 'Download again' },
  )
  if (!confirmed) return
  await run('Could not queue the downloads', async () => {
    await enqueueDownloads({ target: 'redownload', trackIds, priority: 50 })
    found.value = null
    toast.success(trackIds.length === 1 ? 'Download queued' : `${trackIds.length.toLocaleString('en')} downloads queued`)
  })
}

onMounted(() => run('Could not read the setting', async () => {
  // La clave solo existe una vez guardada; ausente = apagado.
  const value = (await settingsApi.getSettingsByKeys([SETTING]))?.[SETTING]
  enabled.value = value === 'true' || value === '1'
}))
</script>

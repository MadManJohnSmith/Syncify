<template>
  <div v-if="visible">
    <ShellBanner
      tone="warn"
      :title="`${countLabel} no longer on disk`"
      dismissible
      dismiss-label="Keep them as they are"
      data-testid="missing-downloads-notice"
      @dismiss="keep"
    >
      They were moved or deleted outside Syncify. Nothing changes until you choose.
      <template #actions>
        <button type="button" class="btn btn--secondary btn--compact" data-testid="missing-downloads-review" @click="review">Review</button>
      </template>
    </ShellBanner>

    <BaseModal
      v-model:open="open"
      title="Downloaded files missing"
      :subtitle="`${countLabel} no longer on disk. The songs are still in your library.`"
      size="lg"
      data-testid="missing-downloads-dialog"
    >
      <ErrorMessage
        v-if="failure"
        variant="inline"
        :title="failure.title"
        :message="failure.message"
      />
      <ul class="max-h-80 overflow-y-auto divide-y divide-line">
        <li v-for="item in missing.listed" :key="item.trackId" class="py-2 min-w-0">
          <p class="text-sm text-ink truncate">{{ item.artist ? `${item.artist} - ${item.title}` : item.title }}</p>
          <p class="text-xs text-ink-2 font-mono break-all select-text">{{ item.filePath }}</p>
        </li>
      </ul>
      <p v-if="unlisted > 0" class="pt-2 text-xs text-ink-2">And {{ unlisted.toLocaleString('en') }} more.</p>
      <template #footer>
        <button type="button" class="btn btn--secondary" data-testid="missing-downloads-keep" :disabled="busy" @click="keep">Keep as they are</button>
        <button type="button" class="btn btn--danger" data-testid="missing-downloads-forget" :disabled="busy" @click="forget">Remove from downloads</button>
        <button type="button" class="btn btn--primary" data-testid="missing-downloads-again" :disabled="busy" @click="downloadAgain">Download again</button>
      </template>
    </BaseModal>
  </div>
</template>

<script setup lang="ts">
/** #674: el usuario decide qué hacer con las descargas cuyo fichero falta. */
import { computed, onActivated, onMounted, ref } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import { enqueueDownloads } from '@/api/downloadEnqueue'
import { forgetMissingDownloads, getMissingDownloads, type MissingDownloads } from '@/api/missingDownloads'
import { useDialog, useToast } from '@/composables/useToast'

const emit = defineEmits<{ changed: [] }>()

/** La más reciente que el usuario decidió dejar: el aviso vuelve con otra nueva. */
const KEPT_KEY = 'syncify_missing_downloads_kept'

const toast = useToast()
const dialog = useDialog()
const missing = ref<MissingDownloads>({ trackIds: [], listed: [], latest: '' })
const kept = ref(localStorage.getItem(KEPT_KEY) ?? '')
const open = ref(false)
const busy = ref(false)
const failure = ref<{ title: string; message: string } | null>(null)

const count = computed(() => missing.value.trackIds.length)
const visible = computed(() => count.value > 0 && (open.value || missing.value.latest > kept.value))
const unlisted = computed(() => count.value - missing.value.listed.length)
const countLabel = computed(() =>
  count.value === 1 ? '1 downloaded file is' : `${count.value.toLocaleString('en')} downloaded files are`)

async function refresh() {
  try {
    missing.value = await getMissingDownloads()
  } catch (error) {
    toast.error('Could not check for missing downloads', String(error))
  }
}
onMounted(refresh)
onActivated(refresh)

function keep() {
  kept.value = missing.value.latest
  localStorage.setItem(KEPT_KEY, kept.value)
  open.value = false
}

async function run(title: string, action: () => Promise<void>) {
  busy.value = true
  failure.value = null
  try {
    await action()
  } catch (error) {
    failure.value = { title, message: String(error) }
  } finally {
    busy.value = false
  }
}

/** Mira el disco antes de enseñar la lista: pueden haber vuelto. */
async function review() {
  open.value = true
  await run('Could not check the disk', async () => {
    missing.value = await getMissingDownloads(true)
    if (count.value === 0) {
      open.value = false
      toast.info('No missing files', 'Every downloaded file is back on disk.')
    }
  })
}

async function downloadAgain() {
  await run('Could not queue the downloads', async () => {
    const trackIds = missing.value.trackIds
    await enqueueDownloads({ target: 'redownload', trackIds, priority: 50 })
    toast.success(trackIds.length === 1 ? 'Download queued' : `${trackIds.length.toLocaleString('en')} downloads queued`)
    open.value = false
    // Las que están en la cola dejan de contar; si su descarga falla, vuelven.
    await refresh()
    emit('changed')
  })
}

async function forget() {
  const trackIds = missing.value.trackIds
  const confirmed = await dialog.confirm(
    `${countLabel.value} no longer on disk. Their download records will be removed; the songs stay in your library as not downloaded. This can't be undone.`,
    { title: 'Remove from downloads?', variant: 'danger', confirmLabel: 'Remove records' },
  )
  if (!confirmed) return
  await run('Could not remove the records', async () => {
    const removed = await forgetMissingDownloads(trackIds)
    open.value = false
    await refresh()
    toast.success(`Removed ${removed.toLocaleString('en')} download ${removed === 1 ? 'record' : 'records'}`)
    emit('changed')
  })
}
</script>

<template>
  <section id="downloads-rejected" class="space-y-4" data-testid="rejected-downloads">
    <h3 class="text-lg font-semibold text-ink">Rejected downloads</h3>
    <p class="text-xs text-ink-2">
      Files that fail verification (wrong track, duration, tags or quality) never enter your library.
      Syncify moves them to a hidden folder and keeps them until you choose a limit or delete them.
    </p>

    <p v-if="status" class="text-sm text-ink" data-testid="rejected-summary">
      <template v-if="status.files">
        {{ fileCount(status.files) }}, {{ formatBytes(status.bytes) }}<template v-if="oldest">, oldest from {{ oldest }}</template>
      </template>
      <template v-else>No rejected files.</template>
    </p>
    <p v-if="status?.folder" class="text-xs text-ink-2 font-mono break-all select-text">{{ status.folder }}</p>

    <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
      <BaseSelect
        data-testid="rejected-max-age"
        label="Delete after"
        :options="ageOptions"
        :model-value="limits.maxAgeDays"
        @change="changeLimits({ maxAgeDays: Number($event) })"
      />
      <BaseSelect
        data-testid="rejected-max-size"
        label="Keep at most"
        :options="sizeOptions"
        :model-value="limits.maxSizeGb"
        @change="changeLimits({ maxSizeGb: Number($event) })"
      />
    </div>
    <p class="text-xs text-ink-2">Over the size limit, the oldest files go first.</p>

    <button
      type="button"
      class="btn btn--danger"
      data-testid="rejected-delete-all"
      :disabled="busy || !status?.files"
      @click="deleteAll"
    >Delete all rejected files</button>

    <ErrorMessage
      v-if="failure"
      variant="inline"
      :title="failure.title"
      :message="failure.message"
      :detail="failure.detail"
    />
  </section>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { computed, nextTick, onMounted, ref } from 'vue'
import BaseSelect from './BaseSelect.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import {
  deleteRejectedDownloads,
  getRejectedDownloadsStatus,
  saveRejectedDownloadsLimits,
  type RejectedDownloadsLimits,
  type RejectedDownloadsRemoval,
  type RejectedDownloadsStatus,
} from '@/api/rejectedDownloads'
import { useDialog, useToast } from '@/composables/useToast'
import { formatBytes } from '@/utils/downloadRow'

const toast = useToast()
const dialog = useDialog()

const status = ref<RejectedDownloadsStatus | null>(null)
const limits = ref<RejectedDownloadsLimits>({ maxAgeDays: 0, maxSizeGb: 0 })
const busy = ref(false)
const failure = ref<{ title: string; message?: string; detail?: string } | null>(null)

/** Un valor guardado que no está en la lista (backup, edición a mano) se muestra igual. */
function withCurrent(values: number[], current: number, none: string, unit: (value: number) => string) {
  return [...new Set([0, ...values, current])]
    .sort((a, b) => a - b)
    .map(value => ({ value, label: value === 0 ? none : unit(value) }))
}
const ageOptions = computed(() =>
  withCurrent([7, 30, 90, 365], limits.value.maxAgeDays, 'Never', days => (days === 365 ? '1 year' : `${days} days`)))
const sizeOptions = computed(() =>
  withCurrent([1, 5, 10, 25], limits.value.maxSizeGb, 'No limit', gb => `${gb} GB`))

const oldest = computed(() => {
  const at = status.value?.oldestAt
  return at ? new Date(at * 1000).toLocaleDateString('en', { year: 'numeric', month: 'short', day: 'numeric' }) : ''
})

function fileCount(count: number): string {
  return count === 1 ? '1 file' : `${count.toLocaleString('en')} files`
}

async function refresh() {
  status.value = await getRejectedDownloadsStatus()
  limits.value = status.value.limits
}

function fail(title: string, error: unknown) {
  failure.value = { title, message: formatActionError(error) }
}

function confirmDeletion(title: string, files: number, bytes: number) {
  return dialog.confirm(`${fileCount(files)} (${formatBytes(bytes)}) will be deleted from disk. This can't be undone.`, {
    title,
    variant: 'danger',
    confirmLabel: 'Delete files',
  })
}

function report(removal: RejectedDownloadsRemoval) {
  if (removal.removedFiles) toast.success(`Deleted ${fileCount(removal.removedFiles)} (${formatBytes(removal.removedBytes)})`)
  if (removal.errors.length) {
    failure.value = {
      title: `Could not delete ${fileCount(removal.errors.length)}`,
      detail: removal.errors.join('\n'),
    }
  }
}

async function changeLimits(change: Partial<RejectedDownloadsLimits>) {
  const previous = limits.value
  const next = { ...previous, ...change }
  limits.value = next
  failure.value = null
  busy.value = true
  try {
    // Un límite nuevo también alcanza a lo que ya está en la carpeta: se dice
    // cuánto antes de guardarlo.
    const preview = await getRejectedDownloadsStatus(next)
    if (preview.expiredFiles > 0
      && !(await confirmDeletion('Apply this limit now?', preview.expiredFiles, preview.expiredBytes))) {
      limits.value = previous
      await nextTick()
      return
    }
    report(await saveRejectedDownloadsLimits(next))
    await refresh()
  } catch (error) {
    limits.value = previous
    fail('Could not save the limit', error)
  } finally {
    busy.value = false
  }
}

async function deleteAll() {
  if (!status.value) return
  failure.value = null
  busy.value = true
  try {
    if (!(await confirmDeletion('Delete all rejected files?', status.value.files, status.value.bytes))) return
    report(await deleteRejectedDownloads())
    await refresh()
  } catch (error) {
    fail('Could not delete the rejected files', error)
  } finally {
    busy.value = false
  }
}

onMounted(() => refresh().catch(error => fail('Could not read the rejected downloads folder', error)))
</script>

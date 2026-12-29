<template>
  <BaseModal
    v-model:open="open"
    title="Export album"
    subtitle="Review every folder, file name and tag before anything is moved."
    size="xl"
    card-testid="album-export-modal"
    :persistent="busy"
    :hide-close="busy"
  >
    <fieldset class="flex flex-wrap gap-4 mb-4" :disabled="busy">
      <legend class="sr-only">Layout</legend>
      <label class="flex items-center gap-2 text-sm text-ink">
        <input type="radio" value="unified" :checked="layout === 'unified'" data-testid="export-layout-unified" @change="chooseLayout('unified')">
        One folder for the album
      </label>
      <label class="flex items-center gap-2 text-sm text-ink">
        <input type="radio" value="by_edition" :checked="layout === 'by_edition'" data-testid="export-layout-by-edition" @change="chooseLayout('by_edition')">
        Separate folder per edition
      </label>
    </fieldset>

    <p v-if="loading" class="flex items-center gap-2 text-sm text-ink-2">
      <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
      Building the preview…
    </p>
    <div v-else-if="error" class="notice-banner is-error items-center" role="alert" data-testid="export-error">
      <p class="flex-1">{{ error }}</p>
      <button
        type="button"
        class="btn btn--ghost btn--compact target-min"
        data-testid="export-retry"
        :disabled="loading"
        @click="preview()"
      >Retry</button>
    </div>
    <template v-else-if="plan">
      <ul v-if="plan.warnings.length" class="notice-banner block mb-3" data-testid="export-warnings">
        <li v-for="warning in plan.warnings" :key="warning">{{ warning }}</li>
      </ul>
      <p v-if="plan.items.length === 0 && plan.unchanged === 0" class="text-sm text-ink-2" data-testid="export-nothing">
        No downloaded files exist for this album yet. Download tracks first before exporting or organizing them.
      </p>
      <p v-else-if="plan.items.length === 0" class="text-sm text-ink-2" data-testid="export-nothing">
        Nothing to move or retag: the downloaded files are already laid out this way.
      </p>
      <template v-else>
        <p class="text-xs text-ink-2 mb-1">Folders</p>
        <ul class="select-text mb-3 text-sm text-ink">
          <li v-for="folder in plan.folders" :key="folder" class="break-all" data-testid="export-folder">{{ relative(folder) }}</li>
        </ul>
        <ul class="select-text divide-y divide-line border border-line rounded-lg">
          <li v-for="item in plan.items" :key="item.newPath" class="px-3 py-2 text-sm" data-testid="export-item">
            <p class="font-medium text-ink">
              <span v-if="item.trackNumber !== null" class="tabular-nums">Disc {{ item.discNumber }} · Track {{ item.trackNumber }} · </span>{{ item.title }}
              <span class="text-ink-2">({{ item.kind === 'cover' ? 'copied' : item.editionTitle }})</span>
            </p>
            <p class="text-ink-2 break-all">{{ relative(item.oldPath) }}</p>
            <p class="text-ink break-all">→ {{ relative(item.newPath) }}</p>
            <p v-for="change in item.tagChanges" :key="change.tag" class="text-xs text-ink-2">
              {{ tagLabel(change.tag) }}: {{ change.from ?? '(empty)' }} → {{ change.to }}
            </p>
          </li>
        </ul>
      </template>
      <p v-if="plan.unchanged > 0" class="text-xs text-ink-2 mt-2">{{ plan.unchanged }} files already in place.</p>
    </template>

    <template #footer>
      <button
        v-if="lastExport"
        type="button"
        class="btn btn--secondary target-min mr-auto flex items-center gap-2"
        data-testid="export-undo"
        :disabled="busy"
        @click="undo"
      >
        <AppIcon v-if="busyAction === 'undo'" :name="ICONS.status.loading" size="sm" class="animate-spin" />
        {{ busyAction === 'undo' ? 'Undoing export...' : `Undo last export (${lastExport.files} files)` }}
      </button>
      <button type="button" class="btn btn--ghost target-min" :disabled="busy" @click="open = false">Close</button>
      <button
        type="button"
        class="btn btn--primary target-min flex items-center gap-2"
        data-testid="export-apply"
        :disabled="busy || loading || !plan || plan.items.length === 0"
        @click="apply"
      >
        <AppIcon v-if="busyAction === 'apply'" :name="ICONS.status.loading" size="sm" class="animate-spin" />
        {{ busyAction === 'apply' ? 'Moving and retagging...' : 'Move and retag' }}
      </button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { computed, ref, watch } from 'vue'
import {
  applyAlbumExport,
  previewAlbumExport,
  undoAlbumExport,
  type ExportLayout,
  type ExportOperation,
  type ExportPlan,
} from '@/api/albumEditions'
import { useToast } from '@/composables/useToast'
import { AppIcon, BaseModal } from '@/components/ui'
import { ICONS } from '@/design/icons'

const props = defineProps<{
  albumId: number
  initialLayout: ExportLayout
  lastExport: ExportOperation | null
}>()
const emit = defineEmits<{
  /** Files moved (apply or undo). */
  changed: []
  layout: [ExportLayout]
}>()
const open = defineModel<boolean>('open', { default: false })

const toast = useToast()
const layout = ref<ExportLayout>('unified')
const plan = ref<ExportPlan | null>(null)
const loading = ref(false)
const busyAction = ref<'apply' | 'undo' | null>(null)
const busy = computed(() => busyAction.value !== null)
const error = ref<string | null>(null)
let request = 0

const TAG_LABELS: Record<string, string> = {
  ALBUM: 'Album',
  ALBUMARTIST: 'Album artist',
  TRACKNUMBER: 'Track number',
  DISCNUMBER: 'Disc number',
}

function tagLabel(tag: string): string {
  const key = tag.trim().toUpperCase()
  if (TAG_LABELS[key]) return TAG_LABELS[key]
  return key
    .split(/[_\s-]+/)
    .filter(Boolean)
    .map((word) => word[0] + word.slice(1).toLowerCase())
    .join(' ') || tag
}

const message = (e: unknown) => formatActionError(e)

async function preview() {
  const current = ++request
  loading.value = true
  error.value = null
  plan.value = null
  try {
    const result = await previewAlbumExport(props.albumId, layout.value)
    if (current === request) plan.value = result
  } catch (e) {
    if (current === request) error.value = message(e)
  } finally {
    if (current === request) loading.value = false
  }
}

watch(open, (on) => {
  if (!on) return
  layout.value = props.initialLayout
  void preview()
})

function chooseLayout(value: ExportLayout) {
  layout.value = value
  emit('layout', value)
  void preview()
}

/** Paths are shown from the library folder down. */
function relative(path: string): string {
  const root = plan.value?.libraryRoot ?? ''
  return root && path.startsWith(root) ? path.slice(root.length).replace(/^[\\/]/, '') : path
}

async function run(
  kind: 'apply' | 'undo',
  action: () => Promise<{ files: number; warnings: string[] }>,
  done: string,
  failed: string,
) {
  if (busy.value) return
  busyAction.value = kind
  try {
    const result = await action()
    if (result.warnings.length > 0) toast.warning(done, result.warnings.join('\n'))
    else toast.success(done, `${result.files} files`)
  } catch (e) {
    toast.error(failed, message(e))
  } finally {
    busyAction.value = null
    emit('changed')
    await preview()
  }
}

function apply() {
  const token = plan.value?.token
  if (!token) return
  void run('apply', () => applyAlbumExport(props.albumId, layout.value, token), 'Album exported', 'Could not export the album')
}

function undo() {
  const operation = props.lastExport
  if (!operation) return
  void run('undo', () => undoAlbumExport(operation.id), 'Export undone', 'Could not undo the export')
}
</script>

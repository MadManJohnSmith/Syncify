<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
/**
 * LibraryDataRepair.vue — #81/#890: datos guardados por arreglar.
 *
 * «Check data» pide los contadores (no escribe). Aplicar pide confirmación; el
 * backend copia la base antes y no borra filas. Los duplicados no se tocan
 * aquí: se confirman arriba, grupo a grupo.
 */
import { computed, ref } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import { applyLibraryRepair, previewLibraryRepair, type LibraryRepairReport } from '@/api/libraryDedup'

defineOptions({ name: 'LibraryDataRepair' })

const report = ref<LibraryRepairReport | null>(null)
const confirming = ref(false)
const busy = ref(false)
const error = ref<string | null>(null)
const notice = ref<string | null>(null)

const fixable = computed(() =>
  report.value
    ? report.value.isrcFixable + report.value.datesFixable + report.value.appleFixable
    : 0
)

const rows = computed(() => {
  const data = report.value
  if (!data) return []
  return [
    ['ISRC codes to rewrite without dashes or spaces', data.isrcFixable],
    ['ISRC codes already used by another track (see duplicates)', data.isrcConflicts],
    ['Impossible release dates to clear or convert', data.datesFixable],
    ['Apple Music tracks that get their source back', data.appleFixable],
    ['Apple Music tracks left for review (no Apple id)', data.appleUnresolved],
    ['Tracks without ISRC', data.tracksWithoutIsrc],
    ['Duplicate groups waiting for your decision', data.duplicateGroups],
  ] as const
})

function message(e: unknown): string {
  return formatActionError(e)
}

async function check(): Promise<void> {
  if (busy.value) return
  busy.value = true
  error.value = null
  notice.value = null
  try {
    report.value = await previewLibraryRepair()
  } catch (e) {
    error.value = message(e)
  } finally {
    busy.value = false
  }
}

async function apply(): Promise<void> {
  if (busy.value) return
  busy.value = true
  error.value = null
  try {
    const applied = await applyLibraryRepair()
    report.value = applied.after
    notice.value = applied.backup
      ? `Data repaired. Nothing was deleted. Backup: ${applied.backup}`
      : 'Nothing needed repairing.'
  } catch (e) {
    error.value = message(e)
  } finally {
    confirming.value = false
    busy.value = false
  }
}
</script>

<template>
  <section class="rounded-xl border border-line bg-surface" data-testid="data-repair">
    <header class="flex flex-wrap items-center justify-between gap-3 px-5 py-4 border-b border-line">
      <div>
        <h2 class="text-base font-semibold text-ink">Stored data</h2>
        <p class="text-xs text-ink-2">
          ISRC codes, release dates and Apple Music sources saved by earlier imports.
        </p>
      </div>
      <button
        type="button"
        class="btn btn--secondary btn--compact target-min text-xs font-semibold"
        data-testid="data-repair-check"
        :disabled="busy"
        @click="check"
      >{{ busy && !confirming ? 'Checking…' : 'Check data' }}</button>
    </header>

    <div v-if="error" class="mx-5 mt-3 select-text" data-testid="data-repair-error">
      <ShellBanner tone="error">{{ error }}</ShellBanner>
    </div>
    <div v-if="notice" class="mx-5 mt-3 select-text" data-testid="data-repair-notice">
      <ShellBanner tone="info">{{ notice }}</ShellBanner>
    </div>

    <div v-if="report" class="px-5 py-4 space-y-3">
      <dl class="text-xs text-ink-2 space-y-1">
        <div v-for="[label, value] in rows" :key="label" class="flex justify-between gap-3" data-testid="data-repair-row">
          <dt>{{ label }}</dt>
          <dd class="font-semibold text-ink">{{ value }}</dd>
        </div>
      </dl>
      <div class="flex justify-end">
        <button
          type="button"
          class="btn btn--primary btn--compact target-min text-xs font-semibold"
          data-testid="data-repair-apply"
          :disabled="busy || !fixable"
          @click="confirming = true"
        >{{ fixable ? `Repair ${fixable}…` : 'Nothing to repair' }}</button>
      </div>
    </div>

    <BaseModal
      :open="confirming"
      :title="`Repair ${fixable} stored values?`"
      role="alertdialog"
      :persistent="busy"
      data-testid="data-repair-confirm"
      @close="confirming = false"
    >
      <p class="text-ink-2">
        The database is backed up first. No track, album or file is deleted.
      </p>
      <template #footer>
        <button
          type="button"
          class="btn btn--secondary"
          data-testid="data-repair-cancel"
          :disabled="busy"
          @click="confirming = false"
        >Cancel</button>
        <button
          type="button"
          class="btn btn--primary"
          data-testid="data-repair-confirm-button"
          :disabled="busy"
          @click="apply"
        >{{ busy ? 'Repairing…' : 'Back up and repair' }}</button>
      </template>
    </BaseModal>
  </section>
</template>

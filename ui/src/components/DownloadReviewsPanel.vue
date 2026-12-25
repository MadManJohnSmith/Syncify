<script setup lang="ts">
/**
 * DownloadReviewsPanel.vue — Reviews → Downloads (#939, puntos 3 y 4).
 *
 * Una descarga que el gate de entrega no pudo confirmar, sin otro candidato que
 * pasara, deja su fichero en la cuarentena de rechazos y espera una decisión:
 *
 * - Keep anyway: el fichero vuelve a su sitio y la descarga se completa.
 * - Reject: el fichero se borra de la cuarentena (dos pasos: Reject → Delete file).
 *
 * El veredicto del gate se muestra entero y seleccionable.
 */
import AppBadge from '@/components/ui/AppBadge.vue'
import { ref } from 'vue'
import {
  resolveDownloadReview,
  type DownloadReview,
  type DownloadReviewAction,
} from '@/api/downloadReviews'
import { TauriError } from '@/api/tauri'

defineOptions({ name: 'DownloadReviewsPanel' })

const props = defineProps<{ reviews: DownloadReview[] }>()
const emit = defineEmits<{
  resolved: [message: string]
  failed: [message: string]
}>()

const busyId = ref<number | null>(null)
const confirmingReject = ref<number | null>(null)

const KIND_LABEL: Record<DownloadReview['kind'], string> = {
  edition_variant: 'Different edition',
  identity_conflict: 'Identity conflict',
}
const KIND_HINT: Record<DownloadReview['kind'], string> = {
  edition_variant:
    'Same artist and title, and the file lasts what the service declares, but its ISRC or length is not the one in your library.',
  identity_conflict:
    'The file has the right ISRC or source, but its details do not match the track in your library.',
}

function errorMessage(cause: unknown): string {
  if (cause instanceof TauriError) return cause.message
  if (cause instanceof Error) return cause.message
  return String(cause)
}

async function resolve(review: DownloadReview, action: DownloadReviewAction): Promise<void> {
  if (busyId.value !== null) return
  busyId.value = review.id
  try {
    await resolveDownloadReview(review.id, action)
    confirmingReject.value = null
    emit(
      'resolved',
      action === 'keep'
        ? `Kept “${review.title}”. The file is back at ${review.destinationPath} and the download is complete.`
        : `Rejected “${review.title}”. The file was deleted from Rejected downloads.`,
    )
  } catch (cause) {
    emit('failed', errorMessage(cause))
  } finally {
    busyId.value = null
  }
}
</script>

<template>
  <section
    class="rounded-xl border border-line bg-surface divide-y divide-line/60"
    aria-label="Downloads waiting for your decision"
    data-testid="download-reviews"
  >
    <article
      v-for="review in props.reviews"
      :key="review.id"
      class="px-4 py-3.5 flex flex-col gap-2"
      data-testid="download-review-item"
      :data-kind="review.kind"
    >
      <div class="flex items-start gap-3">
        <AppBadge tone="warn">{{ KIND_LABEL[review.kind] }}</AppBadge>
        <div class="min-w-0 flex-1">
          <p class="text-sm font-semibold text-ink truncate">{{ review.title }}</p>
          <p class="text-xs text-ink-2 truncate">
            {{ review.artist }}<template v-if="review.service"> · {{ review.service }}</template>
          </p>
        </div>
      </div>
      <p class="text-xs text-ink-2">{{ KIND_HINT[review.kind] }}</p>
      <details class="text-xs">
        <summary class="cursor-pointer text-ink-2">Gate verdict</summary>
        <p class="mt-1 font-mono break-words select-text text-ink" data-testid="download-review-evidence">
          {{ review.evidence }}
        </p>
        <p class="mt-1 break-all select-text text-ink-2">File: {{ review.quarantinedPath }}</p>
      </details>
      <p v-if="!review.filePresent" class="text-xs text-warn" data-testid="download-review-missing">
        The file is no longer in Rejected downloads, so it cannot be kept. Reject closes this review.
      </p>

      <div
        v-if="confirmingReject === review.id"
        class="flex flex-wrap items-center justify-end gap-2"
        data-testid="download-review-confirm-reject"
      >
        <span class="text-xs text-ink-2 mr-auto">Delete this file from Rejected downloads?</span>
        <button
          type="button"
          class="btn btn--secondary btn--compact target-min"
          :disabled="busyId !== null"
          @click="confirmingReject = null"
        >
          Cancel
        </button>
        <button
          type="button"
          class="btn btn--danger-solid btn--compact target-min"
          data-testid="download-review-delete"
          :disabled="busyId !== null"
          @click="resolve(review, 'reject')"
        >
          Delete file
        </button>
      </div>
      <div v-else class="flex flex-wrap items-center justify-end gap-2">
        <span v-if="busyId === review.id" class="text-xs text-ink-2 mr-auto" role="status">Saving…</span>
        <button
          type="button"
          class="btn btn--secondary btn--compact target-min"
          data-testid="download-review-reject"
          :disabled="busyId !== null"
          @click="confirmingReject = review.id"
        >
          Reject
        </button>
        <button
          type="button"
          class="btn btn--primary btn--compact target-min"
          data-testid="download-review-keep"
          :disabled="busyId !== null || !review.filePresent"
          @click="resolve(review, 'keep')"
        >
          Keep anyway
        </button>
      </div>
    </article>
  </section>
</template>

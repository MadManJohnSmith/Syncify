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
import { ref, watch } from 'vue'
import {
  resolveDownloadReview,
  type DownloadReview,
  type DownloadReviewAction,
} from '@/api/downloadReviews'
import { TauriError } from '@/api/tauri'
import { useVirtualWindow } from '@/composables/useVirtualWindow'

defineOptions({ name: 'DownloadReviewsPanel' })

const props = defineProps<{
  reviews: DownloadReview[]
  scrollContainer?: HTMLElement | null
}>()
const emit = defineEmits<{
  resolved: [message: string]
  failed: [message: string]
}>()

const busyId = ref<number | null>(null)
const confirmingReject = ref<number | null>(null)
const expandedIds = ref<Set<number>>(new Set())
const sectionRef = ref<HTMLElement | null>(null)

const DOWNLOAD_BASE_ROW_HEIGHT = 156
const DOWNLOAD_MISSING_EXTRA_HEIGHT = 24
const DOWNLOAD_CONFIRM_EXTRA_HEIGHT = 16
const DOWNLOAD_VIRTUAL_OVERSCAN = 6

function offsetWithinContainer(el: HTMLElement | null, container: HTMLElement | null): number {
  if (!el) return 0
  if (!container) return el.offsetTop
  let offset = 0
  let node: HTMLElement | null = el
  while (node && node !== container) {
    offset += node.offsetTop
    node = node.offsetParent as HTMLElement | null
  }
  return node === container ? offset : el.offsetTop
}

function rowHeightOf(review: DownloadReview): number {
  let height = DOWNLOAD_BASE_ROW_HEIGHT
  if (!review.filePresent) {
    height += DOWNLOAD_MISSING_EXTRA_HEIGHT
  }
  if (expandedIds.value.has(review.id)) {
    const detailChars = review.evidence.length + review.quarantinedPath.length
    height += Math.max(84, Math.ceil(detailChars / 70) * 18 + 36)
  }
  if (confirmingReject.value === review.id) {
    height += DOWNLOAD_CONFIRM_EXTRA_HEIGHT
  }
  return height
}

function rowHeightForIndex(index: number): number {
  const review = props.reviews[index]
  return review ? rowHeightOf(review) : DOWNLOAD_BASE_ROW_HEIGHT
}

const {
  containerRef: downloadContainerRef,
  totalHeight: virtualTotalHeight,
  offsetY: virtualOffsetY,
  visibleItems: visibleReviews,
  handleScroll,
  reset,
} = useVirtualWindow(() => props.reviews, {
  rowHeight: DOWNLOAD_BASE_ROW_HEIGHT,
  rowHeightFor: rowHeightForIndex,
  overscan: DOWNLOAD_VIRTUAL_OVERSCAN,
  initialViewportHeight: 600,
  listOffset: () => offsetWithinContainer(sectionRef.value, props.scrollContainer ?? null),
})

watch(
  () => props.scrollContainer ?? null,
  (el) => {
    downloadContainerRef.value = el
  },
  { immediate: true },
)

function onDetailsToggle(reviewId: number, event: Event): void {
  const open = (event.target as HTMLDetailsElement | null)?.open ?? false
  const next = new Set(expandedIds.value)
  if (open) {
    next.add(reviewId)
  } else {
    next.delete(reviewId)
  }
  expandedIds.value = next
}

defineExpose({ handleScroll, reset })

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
    if (expandedIds.value.has(review.id)) {
      const next = new Set(expandedIds.value)
      next.delete(review.id)
      expandedIds.value = next
    }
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
    ref="sectionRef"
    class="rounded-xl border border-line bg-surface"
    aria-label="Downloads waiting for your decision"
    data-testid="download-reviews"
  >
    <div :style="{ height: virtualTotalHeight + 'px', position: 'relative', width: '100%' }">
      <div
        class="divide-y divide-line/60"
        :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }"
      >
        <article
          v-for="review in visibleReviews"
          :key="review.id"
          :style="{ minHeight: rowHeightOf(review) + 'px' }"
          class="px-4 py-3.5 flex flex-col gap-2 box-border"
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
          <details
            class="text-xs"
            :open="expandedIds.has(review.id)"
            @toggle="onDetailsToggle(review.id, $event)"
          >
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
      </div>
    </div>
  </section>
</template>

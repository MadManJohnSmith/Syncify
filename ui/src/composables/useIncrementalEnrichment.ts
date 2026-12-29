import { formatActionError } from './useActionError'
import { ref, shallowRef, computed, onMounted, onUnmounted } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { TauriEvents } from '@/api/tauri'
import {
  previewLibraryEnrichment,
  startLibraryEnrichment,
  cancelLibraryEnrichment,
  getLibraryEnrichmentStatus,
} from '@/api/enrichment'
import {
  parseEnrichmentEvent,
  type IncrementalProgressEvent,
} from '@/api/enrichmentEvents'
import type {
  EnrichmentMode,
  EnrichmentPreview,
  EnrichmentJobSummary,
  JobStatus,
} from '@/api/types'

function isTerminalStatus(status: JobStatus): boolean {
  return status === 'completed' || status === 'cancelled' || status === 'failed'
}

export function useIncrementalEnrichment() {
  const selectedMode = ref<EnrichmentMode>('incomplete_only')
  const preview = ref<EnrichmentPreview | null>(null)
  const isPreviewLoading = ref(false)
  const isRunning = ref(false)
  const jobSummary = shallowRef<EnrichmentJobSummary | null>(null)
  const errorMessage = ref<string | null>(null)
  let unlistenProgress: UnlistenFn | null = null
  let localRunInFlight = false
  let lastLocalCompletedJobId: string | null = null

  const progressPercent = computed(() => {
    if (!jobSummary.value || jobSummary.value.totalTracks === 0) return 0
    return Math.min(
      100,
      Math.round((jobSummary.value.processedTracks / jobSummary.value.totalTracks) * 100)
    )
  })

  function applyScalarProgress(progress: IncrementalProgressEvent) {
    const existing = jobSummary.value
    const preservedItems =
      existing && existing.jobId === progress.jobId && existing.items.length > 0
        ? existing.items
        : []

    jobSummary.value = {
      jobId: progress.jobId,
      mode: progress.mode,
      status: progress.status,
      totalTracks: progress.totalTracks,
      processedTracks: progress.processedTracks,
      modifiedTracks: progress.modifiedTracks,
      skippedCompleteTracks: progress.skippedCompleteTracks,
      skippedPrecedenceTracks: progress.skippedPrecedenceTracks,
      failedTracks: progress.failedTracks,
      currentTrack: progress.currentTrack,
      currentPhase: progress.currentPhase,
      items: preservedItems,
      availableSources: progress.availableSources,
      startedAt: progress.startedAt,
      completedAt: progress.completedAt,
    }
    isRunning.value = progress.status === 'running' || progress.status === 'queued'

    if (
      isTerminalStatus(progress.status) &&
      !localRunInFlight &&
      progress.jobId !== lastLocalCompletedJobId &&
      preservedItems.length === 0
    ) {
      void fetchStatus()
    }
  }

  async function fetchPreview(mode?: EnrichmentMode, trackIds?: number[]) {
    const targetMode = mode || selectedMode.value
    isPreviewLoading.value = true
    errorMessage.value = null
    try {
      preview.value = await previewLibraryEnrichment(targetMode, trackIds || null)
    } catch (err: unknown) {
      console.error('Failed to fetch enrichment preview:', err)
      errorMessage.value = formatActionError(err)
    } finally {
      isPreviewLoading.value = false
    }
  }

  async function startEnrichment(mode?: EnrichmentMode, trackIds?: number[]) {
    const targetMode = mode || selectedMode.value
    localRunInFlight = true
    isRunning.value = true
    errorMessage.value = null
    try {
      const summary = await startLibraryEnrichment(targetMode, trackIds || null)
      lastLocalCompletedJobId = summary.jobId
      jobSummary.value = summary
      await fetchPreview(targetMode, trackIds)
    } catch (err: unknown) {
      console.error('Failed to run incremental enrichment:', err)
      errorMessage.value = formatActionError(err)
    } finally {
      localRunInFlight = false
      isRunning.value = false
    }
  }

  async function cancelEnrichment() {
    try {
      await cancelLibraryEnrichment()
    } catch (err) {
      console.error('Failed to cancel enrichment:', err)
    }
  }

  async function fetchStatus() {
    try {
      const status = await getLibraryEnrichmentStatus()
      if (status) {
        jobSummary.value = status
        isRunning.value = status.status === 'running' || status.status === 'queued'
      }
    } catch (err) {
      console.error('Failed to fetch enrichment status:', err)
    }
  }

  onMounted(async () => {
    try {
      unlistenProgress = await listen<unknown>(TauriEvents.ENRICHMENT_PROGRESS, (event) => {
        const parsed = parseEnrichmentEvent(event.payload)
        if (parsed?.kind === 'incrementalProgress') {
          applyScalarProgress(parsed)
          return
        }
        if (parsed?.kind !== 'incrementalSummary') return
        const existing = jobSummary.value
        const preservedItems =
          parsed.items.length === 0 &&
          existing &&
          existing.jobId === parsed.jobId &&
          existing.items.length > 0
            ? existing.items
            : parsed.items
        jobSummary.value = {
          ...parsed,
          items: preservedItems,
        }
        isRunning.value = parsed.status === 'running' || parsed.status === 'queued'
        if (
          isTerminalStatus(parsed.status) &&
          !localRunInFlight &&
          parsed.jobId !== lastLocalCompletedJobId &&
          preservedItems.length === 0
        ) {
          void fetchStatus()
        }
      })
      await fetchPreview()
      await fetchStatus()
    } catch (err) {
      console.error('Failed to mount useIncrementalEnrichment:', err)
    }
  })

  onUnmounted(() => {
    if (unlistenProgress) {
      unlistenProgress()
    }
  })

  return {
    selectedMode,
    preview,
    isPreviewLoading,
    isRunning,
    jobSummary,
    errorMessage,
    progressPercent,
    fetchPreview,
    startEnrichment,
    cancelEnrichment,
    fetchStatus,
  }
}

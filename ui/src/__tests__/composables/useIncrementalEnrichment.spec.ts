import { describe, expect, it, vi, beforeEach } from 'vitest'
import { defineComponent, isReactive } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import type { EnrichmentJobSummary, EnrichmentPreview } from '@/api/types'

const listeners: Array<(event: { payload: unknown }) => void> = []

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (_event: string, handler: (event: { payload: unknown }) => void) => {
    listeners.push(handler)
    return () => {
      const index = listeners.indexOf(handler)
      if (index >= 0) listeners.splice(index, 1)
    }
  }),
}))

const previewMock = vi.fn<() => Promise<EnrichmentPreview>>()
const startMock = vi.fn<() => Promise<EnrichmentJobSummary>>()
const cancelMock = vi.fn<() => Promise<void>>()
const statusMock = vi.fn<() => Promise<EnrichmentJobSummary | null>>()

vi.mock('@/api/enrichment', () => ({
  previewLibraryEnrichment: (...args: unknown[]) => previewMock(...(args as [])),
  startLibraryEnrichment: (...args: unknown[]) => startMock(...(args as [])),
  cancelLibraryEnrichment: (...args: unknown[]) => cancelMock(...(args as [])),
  getLibraryEnrichmentStatus: (...args: unknown[]) => statusMock(...(args as [])),
}))

import { useIncrementalEnrichment } from '@/composables/useIncrementalEnrichment'

function makeSummary(overrides: Partial<EnrichmentJobSummary> = {}): EnrichmentJobSummary {
  return {
    jobId: 'job-1',
    mode: 'incomplete_only',
    status: 'completed',
    totalTracks: 2,
    processedTracks: 2,
    modifiedTracks: 1,
    skippedCompleteTracks: 1,
    skippedPrecedenceTracks: 0,
    failedTracks: 0,
    currentTrack: null,
    currentPhase: 'Finished',
    items: [
      {
        trackId: 101,
        trackTitle: 'Voyager',
        artistName: 'Daft Punk',
        requestedFields: ['genre'],
        modifiedFields: ['genre'],
        previousProvenance: {},
        newProvenance: { genre: 'MusicBrainz' },
        provider: 'MusicBrainz',
        confidence: 0.95,
        durationMs: 12,
        error: null,
        status: 'persisted',
      },
    ],
    availableSources: ['MusicBrainz', 'Qobuz'],
    startedAt: '2026-12-27T00:00:00Z',
    completedAt: '2026-12-27T00:01:00Z',
    ...overrides,
  }
}

function mountComposable() {
  let state!: ReturnType<typeof useIncrementalEnrichment>
  const Wrapper = defineComponent({
    setup() {
      state = useIncrementalEnrichment()
      return () => null
    },
  })
  const wrapper = mount(Wrapper)
  return { wrapper, state }
}

describe('useIncrementalEnrichment', () => {
  beforeEach(() => {
    listeners.length = 0
    vi.clearAllMocks()
    previewMock.mockResolvedValue({
      totalTracks: 100,
      totalEligible: 10,
      totalComplete: 90,
      totalSkippedPrecedence: 0,
      availableSources: ['MusicBrainz', 'Qobuz'],
      mode: 'incomplete_only',
    })
    statusMock.mockResolvedValue(null)
    cancelMock.mockResolvedValue(undefined)
  })

  it('applies scalar incrementalProgress updates without deep reactive proxies on items', async () => {
    const { wrapper, state } = mountComposable()
    await flushPromises()

    expect(listeners).toHaveLength(1)

    listeners[0]({
      payload: {
        kind: 'incrementalProgress',
        jobId: 'job-live',
        mode: 'incomplete_only',
        status: 'running',
        totalTracks: 1000,
        processedTracks: 250,
        modifiedTracks: 100,
        skippedCompleteTracks: 140,
        skippedPrecedenceTracks: 8,
        failedTracks: 2,
        currentTrack: 'Artist - Track 250',
        currentPhase: 'Enriching',
        availableSources: ['MusicBrainz', 'Qobuz'],
        startedAt: '2026-12-27T00:00:00Z',
        completedAt: null,
      },
    })

    expect(state.isRunning.value).toBe(true)
    expect(state.progressPercent.value).toBe(25)
    expect(state.jobSummary.value?.currentTrack).toBe('Artist - Track 250')
    expect(state.jobSummary.value?.currentPhase).toBe('Enriching')
    expect(state.jobSummary.value?.items).toEqual([])
    expect(isReactive(state.jobSummary.value)).toBe(false)
    expect(isReactive(state.jobSummary.value?.items)).toBe(false)

    wrapper.unmount()
  })

  it('preserves completed items from local startEnrichment and avoids redundant fetchStatus', async () => {
    let resolveStart!: (summary: EnrichmentJobSummary) => void
    startMock.mockImplementation(
      () =>
        new Promise<EnrichmentJobSummary>((resolve) => {
          resolveStart = resolve
        })
    )

    const { wrapper, state } = mountComposable()
    await flushPromises()
    expect(statusMock).toHaveBeenCalledTimes(1)

    const runPromise = state.startEnrichment('incomplete_only')

    // Terminal scalar event arrives while local startEnrichment is still resolving.
    listeners[0]({
      payload: {
        kind: 'incrementalProgress',
        jobId: 'job-local',
        mode: 'incomplete_only',
        status: 'completed',
        totalTracks: 2,
        processedTracks: 2,
        modifiedTracks: 1,
        skippedCompleteTracks: 1,
        skippedPrecedenceTracks: 0,
        failedTracks: 0,
        currentTrack: null,
        currentPhase: 'Finished',
        availableSources: ['MusicBrainz', 'Qobuz'],
        startedAt: '2026-12-27T00:00:00Z',
        completedAt: '2026-12-27T00:01:00Z',
      },
    })
    expect(statusMock).toHaveBeenCalledTimes(1)

    const finalSummary = makeSummary({ jobId: 'job-local' })
    resolveStart(finalSummary)
    await runPromise

    expect(state.isRunning.value).toBe(false)
    expect(state.jobSummary.value?.items).toHaveLength(1)
    expect(state.jobSummary.value?.items[0].trackTitle).toBe('Voyager')

    // A late scalar event for the same job must not overwrite completed items.
    listeners[0]({
      payload: {
        kind: 'incrementalProgress',
        jobId: 'job-local',
        mode: 'incomplete_only',
        status: 'completed',
        totalTracks: 2,
        processedTracks: 2,
        modifiedTracks: 1,
        skippedCompleteTracks: 1,
        skippedPrecedenceTracks: 0,
        failedTracks: 0,
        currentTrack: null,
        currentPhase: 'Finished',
        availableSources: ['MusicBrainz', 'Qobuz'],
        startedAt: '2026-12-27T00:00:00Z',
        completedAt: '2026-12-27T00:01:00Z',
      },
    })

    expect(state.jobSummary.value?.items).toHaveLength(1)
    expect(statusMock).toHaveBeenCalledTimes(1)

    wrapper.unmount()
  })

  it.each(['completed', 'cancelled', 'failed'] as const)(
    'calls fetchStatus to hydrate items when an external job reaches terminal status %s',
    async (terminalStatus) => {
      const { wrapper, state } = mountComposable()
      await flushPromises()
      expect(statusMock).toHaveBeenCalledTimes(1)

      const hydrated = makeSummary({ jobId: 'job-external', status: terminalStatus })
      statusMock.mockResolvedValueOnce(hydrated)

      listeners[0]({
        payload: {
          kind: 'incrementalProgress',
          jobId: 'job-external',
          mode: 'selection',
          status: terminalStatus,
          totalTracks: 2,
          processedTracks: 2,
          modifiedTracks: 1,
          skippedCompleteTracks: 1,
          skippedPrecedenceTracks: 0,
          failedTracks: terminalStatus === 'failed' ? 1 : 0,
          currentTrack: null,
          currentPhase: 'Finished',
          availableSources: ['MusicBrainz', 'Qobuz'],
          startedAt: '2026-12-27T00:00:00Z',
          completedAt: '2026-12-27T00:01:00Z',
        },
      })
      await flushPromises()

      expect(statusMock).toHaveBeenCalledTimes(2)
      expect(state.isRunning.value).toBe(false)
      expect(state.jobSummary.value?.items).toHaveLength(1)
      expect(state.jobSummary.value?.status).toBe(terminalStatus)

      wrapper.unmount()
    }
  )
})

import { describe, expect, it, vi, beforeEach } from 'vitest'
import { effectScope } from 'vue'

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

import { useEnrichmentProgress } from '@/composables/useEnrichmentProgress'
import { parseEnrichmentEvent } from '@/api/enrichmentEvents'

describe('useEnrichmentProgress', () => {
  beforeEach(() => {
    listeners.length = 0
  })

  it('arranca con progreso inicial y lo sustituye por el evento tipado', async () => {
    const scope = effectScope()
    const useProgress = scope.run(() => useEnrichmentProgress())
    expect(useProgress).toBeDefined()

    await useProgress!.start()
    expect(useProgress!.progress.value?.total).toBe(0)

    listeners[0]({
      payload: {
        kind: 'musicbrainz',
        status: 'processing',
        total: 10,
        current: 4,
        enriched: 4,
        failed: 0,
        currentTrack: 'Artist - Title',
      },
    })

    expect(useProgress!.progress.value).toMatchObject({
      kind: 'musicbrainz',
      status: 'processing',
      total: 10,
      current: 4,
    })

    useProgress!.stop()
    expect(useProgress!.progress.value).toBeNull()
    scope.stop()
  })

  it('mapea eventos escalares incrementalProgress a MusicBrainzProgress', async () => {
    const scope = effectScope()
    const useProgress = scope.run(() => useEnrichmentProgress())!

    await useProgress.start()
    listeners[0]({
      payload: {
        kind: 'incrementalProgress',
        jobId: 'job-scalar',
        mode: 'selection',
        status: 'running',
        totalTracks: 25,
        processedTracks: 10,
        modifiedTracks: 6,
        skippedCompleteTracks: 2,
        skippedPrecedenceTracks: 1,
        failedTracks: 1,
        currentTrack: 'Daft Punk - Voyager',
        currentPhase: 'Enriching',
        availableSources: ['MusicBrainz'],
        startedAt: '2026-12-27T00:00:00Z',
        completedAt: null,
      },
    })

    expect(useProgress.progress.value).toMatchObject({
      kind: 'musicbrainz',
      status: 'processing',
      total: 25,
      current: 10,
      enriched: 6,
      failed: 1,
      currentTrack: 'Daft Punk - Voyager',
    })
    scope.stop()
  })

  it('decodifica incrementalProgress sin items y mantiene compatibilidad con incrementalSummary sin items', () => {
    const scalar = parseEnrichmentEvent({
      kind: 'incrementalProgress',
      jobId: 'job-1',
      mode: 'incomplete_only',
      status: 'running',
      totalTracks: 10000,
      processedTracks: 500,
      modifiedTracks: 200,
      skippedCompleteTracks: 250,
      skippedPrecedenceTracks: 45,
      failedTracks: 5,
      currentTrack: 'Artist - Track',
      currentPhase: 'Enriching',
      availableSources: ['MusicBrainz', 'Qobuz'],
      startedAt: '2026-12-27T00:00:00Z',
      completedAt: null,
    })

    expect(scalar).toMatchObject({
      kind: 'incrementalProgress',
      jobId: 'job-1',
      totalTracks: 10000,
      processedTracks: 500,
      modifiedTracks: 200,
      failedTracks: 5,
      currentTrack: 'Artist - Track',
      currentPhase: 'Enriching',
    })
    expect('items' in (scalar as object)).toBe(false)

    const legacy = parseEnrichmentEvent({
      kind: 'incrementalSummary',
      jobId: 'job-legacy',
      mode: 'selection',
      status: 'completed',
      totalTracks: 3,
      processedTracks: 3,
      modifiedTracks: 2,
      failedTracks: 0,
    })
    expect(legacy).toMatchObject({
      kind: 'incrementalSummary',
      jobId: 'job-legacy',
      totalTracks: 3,
      items: [],
    })
  })

  it('sigue también el resumen de un trabajo sobre una selección', async () => {
    const scope = effectScope()
    const useProgress = scope.run(() => useEnrichmentProgress())!

    await useProgress.start()
    listeners[0]({
      payload: {
        kind: 'incrementalSummary', jobId: 'j', mode: 'selection', status: 'running',
        totalTracks: 5, processedTracks: 2, modifiedTracks: 1, failedTracks: 1, currentTrack: 'Artist - Title',
      },
    })

    expect(useProgress.progress.value).toMatchObject({
      total: 5, current: 2, enriched: 1, failed: 1, currentTrack: 'Artist - Title',
    })
    scope.stop()
  })

  it('ignora eventos que no son del contrato', async () => {
    const scope = effectScope()
    const useProgress = scope.run(() => useEnrichmentProgress())!

    await useProgress.start()
    listeners[0]({ payload: { kind: 'lastfm_genre', current: 99 } })

    expect(useProgress.progress.value?.total).toBe(0)
    scope.stop()
  })
})

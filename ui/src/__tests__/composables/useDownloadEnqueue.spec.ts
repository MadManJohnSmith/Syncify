import { describe, it, expect, vi, beforeEach } from 'vitest'

const { invokeMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
}))

vi.mock('@/api/tauri', () => ({ invokeCommand: invokeMock }))

import { useDownloadEnqueue } from '@/composables/useDownloadEnqueue'
import { useToast } from '@/composables/useToast'

describe('useDownloadEnqueue', () => {
  beforeEach(() => {
    invokeMock.mockReset()
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach((t) => dismiss(t.id))
  })

  it('enqueues a single track and omits qualityPreference when not provided', async () => {
    invokeMock.mockResolvedValue({
      jobId: 10,
      selected: 1,
      enqueued: 1,
      deduplicated: 0,
      skipped: 0,
      skipReasons: [],
      tracks: [],
    })

    const { enqueueTrackDownload } = useDownloadEnqueue()
    const res = await enqueueTrackDownload({ trackId: 701, title: 'Midnight Song' })

    expect(res?.enqueued).toBe(1)
    expect(invokeMock).toHaveBeenCalledWith('enqueue_downloads', {
      request: {
        target: 'tracks',
        trackIds: [701],
        allowFallback: true,
      },
    })
    const { toasts } = useToast()
    expect(toasts.value).toHaveLength(1)
    expect(toasts.value[0]).toMatchObject({
      type: 'success',
      title: 'Queued for download',
      description: 'Midnight Song',
    })
  })

  it('passes caller-supplied provider, quality, priority, job metadata, and custom success copy', async () => {
    invokeMock.mockResolvedValue({
      jobId: 22,
      selected: 3,
      enqueued: 2,
      deduplicated: 1,
      skipped: 0,
      skipReasons: [],
      tracks: [],
    })

    const { enqueueTrackBatchDownload } = useDownloadEnqueue()
    const res = await enqueueTrackBatchDownload({
      trackIds: [1, 2, 3],
      qualityPreference: 'hires',
      serviceName: 'tidal',
      priority: 50,
      allowFallback: false,
      jobKind: 'playlist',
      jobLabel: 'Road Trip',
      playlistId: 99,
      successTitle: 'Tracks queued',
      successDescription: (r) => `${r.enqueued} of 3 in the download queue.`,
    })

    expect(res?.jobId).toBe(22)
    expect(invokeMock).toHaveBeenCalledWith('enqueue_downloads', {
      request: {
        target: 'tracks',
        trackIds: [1, 2, 3],
        allowFallback: false,
        qualityPreference: 'hires',
        serviceName: 'tidal',
        priority: 50,
        jobKind: 'playlist',
        jobLabel: 'Road Trip',
        playlistId: 99,
      },
    })
    const { toasts } = useToast()
    expect(toasts.value).toHaveLength(1)
    expect(toasts.value[0]).toMatchObject({
      type: 'success',
      title: 'Tracks queued',
      description: '2 of 3 in the download queue.',
    })
  })

  it('shows warning toast on single-track and batch refusal', async () => {
    invokeMock.mockResolvedValue({
      jobId: 0,
      selected: 1,
      enqueued: 0,
      deduplicated: 1,
      skipped: 0,
      skipReasons: ['Already downloaded'],
      tracks: [],
    })

    const { enqueueTrackDownload, enqueueTrackBatchDownload } = useDownloadEnqueue()

    await enqueueTrackDownload({ trackId: 42, title: 'Echoes' })
    await enqueueTrackBatchDownload({ trackIds: [42, 43] })

    const { toasts } = useToast()
    expect(toasts.value).toHaveLength(2)
    expect(toasts.value[0]).toMatchObject({
      type: 'warning',
      title: 'Nothing queued',
      description: 'Already downloaded',
    })
    expect(toasts.value[1]).toMatchObject({
      type: 'warning',
      title: 'Not queued',
      description: 'Echoes: Already downloaded',
    })
  })

  it('classifies SourceIdentityMissing errors and shows fallback error toasts for other failures', async () => {
    const { enqueueTrackDownload, enqueueTrackBatchDownload } = useDownloadEnqueue()
    const { toasts, dismiss } = useToast()

    invokeMock.mockRejectedValueOnce(new Error('SourceIdentityMissing: no provider match'))
    const missingSingle = await enqueueTrackDownload({ trackId: 7, title: 'Lost Track' })
    expect(missingSingle).toBeNull()
    expect(toasts.value[0]).toMatchObject({
      type: 'error',
      title: 'Source identity missing',
      description: 'Track "Lost Track" has no available streaming provider source.',
    })

    dismiss(toasts.value[0].id)

    invokeMock.mockRejectedValueOnce(new Error('SourceIdentityMissing: album missing'))
    const missingBatch = await enqueueTrackBatchDownload({ trackIds: [7, 8] })
    expect(missingBatch).toBeNull()
    expect(toasts.value[0]).toMatchObject({
      type: 'error',
      title: 'Source identity missing',
      description: 'One or more tracks have no available streaming provider source.',
    })

    dismiss(toasts.value[0].id)

    invokeMock.mockRejectedValueOnce(new Error('Database busy'))
    const fallbackSingle = await enqueueTrackDownload({ trackId: 7, title: 'Lost Track' })
    expect(fallbackSingle).toBeNull()
    expect(toasts.value[0]).toMatchObject({
      type: 'error',
      title: 'Failed to queue download',
      description: 'Database busy',
    })

    dismiss(toasts.value[0].id)

    invokeMock.mockRejectedValueOnce(new Error('Disk full'))
    const fallbackBatch = await enqueueTrackBatchDownload({
      trackIds: [7, 8],
      errorTitle: 'Could not queue the download',
    })
    expect(fallbackBatch).toBeNull()
    expect(toasts.value[0]).toMatchObject({
      type: 'error',
      title: 'Could not queue the download',
      description: 'Disk full',
    })
  })
})

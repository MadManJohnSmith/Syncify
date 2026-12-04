/**
 * #617: acción explícita en Descargas para limpiar las filas completadas cuyo
 * fichero ya no existe. Nunca borra sin confirmación ni toca ficheros.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, confirm: confirmMock }
})

import DownloadsView from '../../views/DownloadsView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'

const mockQueueItems = [
  {
    id: 1,
    track_id: 101,
    target_title: 'Already There',
    target_artist: 'Artist',
    target_album: 'Album',
    service_name: 'qobuz',
    quality_preference: 'lossless',
    status: 'complete',
    priority: 50,
    progress_percent: 100,
    error_message: null,
    created_at: '2026-12-04T04:00:00Z',
    started_at: '2026-12-04T04:01:00Z',
    completed_at: '2026-12-04T04:03:00Z',
  },
]

const mockStats = {
  total: 1,
  queued: 0,
  downloading: 0,
  completed: 1,
  failed: 0,
  cancelled: 0,
  paused: 0,
}

function mountView() {
  return mount(DownloadsView)
}

function installQueueMocks(extra: (command: string) => unknown) {
  mockInvoke((command) => {
    const overridden = extra(command)
    if (overridden !== undefined) return overridden
    if (command === 'get_queue') return mockQueueItems
    if (command === 'get_queue_stats') return mockStats
    if (command === 'get_worker_status') return { running: true, paused: false, max_concurrent: 3 }
    if (command === 'audit_download_queue') return { total_items: 1 }
  })
}

describe('DownloadsView missing-file cleanup (#617)', () => {
  beforeEach(() => {
    resetMocks()
    vi.mocked(invoke).mockClear()
    confirmMock.mockReset()
    confirmMock.mockResolvedValue(true)
  })

  it('asks for confirmation with the count and deletes nothing when cancelled', async () => {
    const remove = vi.fn(() => 2)
    installQueueMocks((command) => {
      if (command === 'count_missing_download_files') return 2
      if (command === 'remove_missing_download_rows') return remove()
    })
    confirmMock.mockResolvedValue(false)

    const wrapper = mountView()
    await flushPromises()

    await wrapper.find('[data-testid="clean-missing-rows"]').trigger('click')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('count_missing_download_files')
    expect(confirmMock).toHaveBeenCalledTimes(1)
    expect(String(confirmMock.mock.calls[0][0])).toContain('2')
    expect(invoke).not.toHaveBeenCalledWith('remove_missing_download_rows')
    expect(remove).not.toHaveBeenCalled()
  })

  it('removes the reported rows only after the user confirms', async () => {
    const remove = vi.fn(() => 2)
    installQueueMocks((command) => {
      if (command === 'count_missing_download_files') return 2
      if (command === 'remove_missing_download_rows') return remove()
    })

    const wrapper = mountView()
    await flushPromises()

    await wrapper.find('[data-testid="clean-missing-rows"]').trigger('click')
    await flushPromises()

    expect(confirmMock).toHaveBeenCalledTimes(1)
    expect(invoke).toHaveBeenCalledWith('remove_missing_download_rows')
    expect(remove).toHaveBeenCalledTimes(1)
  })

  it('informs the empty state and skips confirmation when there is nothing to clean', async () => {
    installQueueMocks((command) => {
      if (command === 'count_missing_download_files') return 0
    })

    const wrapper = mountView()
    await flushPromises()

    await wrapper.find('[data-testid="clean-missing-rows"]').trigger('click')
    await flushPromises()

    expect(confirmMock).not.toHaveBeenCalled()
    expect(invoke).not.toHaveBeenCalledWith('remove_missing_download_rows')
    expect(wrapper.find('[data-testid="missing-rows-notice"]').text()).toContain('No missing files')
  })
})

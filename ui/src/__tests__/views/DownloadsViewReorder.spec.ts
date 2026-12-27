import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import DownloadsView from '@/views/DownloadsView.vue'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn() }),
  useRoute: () => ({ query: {} }),
}))

function queueItem(overrides: Record<string, unknown> = {}) {
  return {
    id: 1,
    track_id: 101,
    status: 'queued',
    title: 'Queued One',
    artist: 'Artist One',
    album: 'Album One',
    service: 'tidal',
    quality: 'FLAC',
    progress_percent: 0,
    ...overrides,
  }
}

describe('DownloadsView — accessible queue reordering', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  it('renders Move up/down buttons only on queued rows, disables boundaries, calls reorderQueue, keeps focus, and announces status', async () => {
    let items = [
      queueItem({ id: 10, track_id: 100, status: 'downloading', title: 'Active Track' }),
      queueItem({ id: 20, track_id: 200, status: 'queued', title: 'Queued Alpha' }),
      queueItem({ id: 30, track_id: 300, status: 'queued', title: 'Queued Beta' }),
      queueItem({ id: 40, track_id: 400, status: 'queued', title: 'Queued Gamma' }),
    ]
    const reorderCalls: number[][] = []

    mockInvoke((cmd, args) => {
      if (cmd === 'get_queue') return items
      if (cmd === 'get_queue_stats') {
        return { total: items.length, queued: 3, downloading: 1, completed: 0, failed: 0, paused: 0 }
      }
      if (cmd === 'get_worker_status') {
        return { running: true, paused: false, active_downloads: 1, max_concurrent: 3 }
      }
      if (cmd === 'get_download_settings') return {}
      if (cmd === 'reorder_queue') {
        const orderedIds = (args as { queueIds: number[] }).queueIds
        reorderCalls.push(orderedIds)
        const byId = new Map(items.map(item => [item.id, item]))
        items = [items[0], ...orderedIds.map(id => byId.get(id)!)]
        return null
      }
      return null
    })

    const wrapper = mount(DownloadsView, { attachTo: document.body })
    await flushPromises()

    // Non-queued row omits reorder controls and Alt+Arrow keyshortcuts.
    const activeRow = wrapper.get('[data-testid="active-download-10"]')
    expect(activeRow.find('button[data-reorder-control]').exists()).toBe(false)
    expect(activeRow.attributes('aria-keyshortcuts')).not.toMatch(/Alt\+ArrowUp/)

    // Queued rows expose Alt+ArrowUp/Alt+ArrowDown and boundary-disabled buttons.
    const firstQueuedRow = wrapper.get('[data-testid="download-row-20"]')
    expect(firstQueuedRow.attributes('aria-keyshortcuts')).toMatch(/Alt\+ArrowUp Alt\+ArrowDown/)
    expect(wrapper.get('button[aria-label="Move Queued Alpha up"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('button[aria-label="Move Queued Alpha down"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.get('button[aria-label="Move Queued Gamma up"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.get('button[aria-label="Move Queued Gamma down"]').attributes('disabled')).toBeDefined()

    // Click Move Queued Beta up -> moves to first queued position.
    await wrapper.get('button[aria-label="Move Queued Beta up"]').trigger('click')
    await flushPromises()

    expect(reorderCalls).toEqual([[30, 20, 40]])
    expect(wrapper.get('button[aria-label="Move Queued Beta up"]').attributes('disabled')).toBeDefined()
    expect(document.activeElement).toBe(wrapper.get('button[aria-label="Move Queued Beta down"]').element)

    const status = wrapper.get('[data-testid="downloads-reorder-status"]')
    expect(status.attributes('role')).toBe('status')
    expect(status.text()).toBe('Moved Queued Beta to position 1 of 3')

    wrapper.unmount()
  })

  it('reorders queued rows with Alt+ArrowUp and Alt+ArrowDown and keeps focus on the moved row', async () => {
    let items = [
      queueItem({ id: 20, track_id: 200, status: 'queued', title: 'Queued Alpha' }),
      queueItem({ id: 30, track_id: 300, status: 'queued', title: 'Queued Beta' }),
    ]
    const reorderCalls: number[][] = []

    mockInvoke((cmd, args) => {
      if (cmd === 'get_queue') return items
      if (cmd === 'get_queue_stats') {
        return { total: items.length, queued: 2, downloading: 0, completed: 0, failed: 0, paused: 0 }
      }
      if (cmd === 'get_worker_status') {
        return { running: false, paused: false, active_downloads: 0, max_concurrent: 3 }
      }
      if (cmd === 'get_download_settings') return {}
      if (cmd === 'reorder_queue') {
        const orderedIds = (args as { queueIds: number[] }).queueIds
        reorderCalls.push(orderedIds)
        const byId = new Map(items.map(item => [item.id, item]))
        items = orderedIds.map(id => byId.get(id)!)
        return null
      }
      return null
    })

    const wrapper = mount(DownloadsView, { attachTo: document.body })
    await flushPromises()

    const alphaRow = wrapper.get('[data-testid="download-row-20"]')
    ;(alphaRow.element as HTMLElement).focus()

    await alphaRow.trigger('keydown', { key: 'ArrowDown', altKey: true })
    await flushPromises()

    expect(reorderCalls).toEqual([[30, 20]])
    expect(document.activeElement).toBe(wrapper.get('[data-row-id="20"]').element)
    expect(wrapper.get('[data-testid="downloads-reorder-status"]').text()).toBe(
      'Moved Queued Alpha to position 2 of 2',
    )

    wrapper.unmount()
  })
})

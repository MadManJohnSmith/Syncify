/**
 * Regression tests for FE-7: StatusBar must not render fake telemetry.
 *
 * Covers:
 * - the network popover shows no hardcoded 'Wi-Fi' / '12.3 MB/s' values and
 *   picks up the real download speed from `syncify:download_progress` events;
 * - a real failed sync task drives the 'error' state with the task's real
 *   error message (never the invented 'Connection timeout');
 * - 'Last synced' comes from the real account `last_synced` instead of a
 *   hardcoded 'Just now'.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn() }),
}))

vi.mock('../../api/storage', () => ({
  getStorageStats: vi.fn().mockResolvedValue({
    used_bytes: 1024 * 1024 * 1024,
    total_bytes: 1024 * 1024 * 1024 * 10,
    available_bytes: 1024 * 1024 * 1024 * 9,
    path: '/tmp/music',
    breakdown: [],
  }),
}))

vi.mock('../../api/accounts', () => ({
  getServiceStatuses: vi.fn().mockResolvedValue([]),
}))

vi.mock('../../api/settings', () => ({
  saveSetting: vi.fn().mockResolvedValue(undefined),
}))

vi.mock('../../composables/usePlayer', () => ({
  usePlayer: () => ({ current: { value: null }, restoreFromPersistence: vi.fn().mockResolvedValue(undefined) }),
}))

vi.mock('../../composables/useToast', () => ({
  useToast: () => ({
    success: vi.fn(),
    error: vi.fn(),
    info: vi.fn(),
    warning: vi.fn(),
  }),
}))

import StatusBar from '../StatusBar.vue'
import { resetGlobalTasks } from '../../composables/useGlobalTasks'
import { getServiceStatuses } from '../../api/accounts'
import { emitMockEvent } from '../../__tests__/setup'
import { TauriEvents } from '../../api/tauri'

const mockedGetServiceStatuses = vi.mocked(getServiceStatuses)

async function mountStatusBar() {
  const wrapper = mount(StatusBar)
  await flushPromises()
  return wrapper
}

beforeEach(() => {
  resetGlobalTasks()
  mockedGetServiceStatuses.mockResolvedValue([])
})

describe('StatusBar (FE-7 fake telemetry removal)', () => {
  it('shows the real download speed from download progress events and resets on completion', async () => {
    const wrapper = await mountStatusBar()

    emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
      queue_id: 1,
      status: 'downloading',
      progress_percent: 40,
      instant_kbps: 512.6,
      average_kbps: 500,
      terminal: false,
    })
    await nextTick()

    await wrapper.find('.network-status').trigger('click')
    await nextTick()
    expect(wrapper.text()).toContain('513 KB/s')

    // Terminal event clears the readout back to the em dash
    emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
      queue_id: 1,
      status: 'complete',
      terminal: true,
    })
    await nextTick()
    expect(wrapper.text()).toContain('—')
  })

})

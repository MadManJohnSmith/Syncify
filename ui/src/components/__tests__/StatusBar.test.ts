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
import axe from 'axe-core'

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
import { useGlobalTasks, resetGlobalTasks } from '../../composables/useGlobalTasks'
import { getServiceStatuses } from '../../api/accounts'
import { emitMockEvent } from '../../__tests__/setup'
import { TauriEvents } from '../../api/tauri'

const mockedGetServiceStatuses = vi.mocked(getServiceStatuses)

function sqliteTimestamp(msAgo: number): string {
  const d = new Date(Date.now() - msAgo)
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ` +
    `${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`
}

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

  it('drives the sync error state from a real failed sync task with its real message', async () => {
    const wrapper = await mountStatusBar()
    const { addTask } = useGlobalTasks()

    addTask({
      id: 'sync-qobuz',
      type: 'sync',
      name: 'Syncing Qobuz',
      status: 'failed',
      progress: 30,
      error: 'Qobuz session expired',
    })
    await nextTick()

    const text = wrapper.text()
    expect(text).toContain('Background process failed')
    expect(text).not.toContain('Connection timeout')

    // Open the sync popover: the real error message is shown, not an invented one
    await wrapper.find('.sync-status').trigger('click')
    await nextTick()
    expect(wrapper.text()).toContain('Qobuz session expired')
    expect(wrapper.text()).not.toContain('Connection timeout')
  })

  it('shows "Last synced" from the real account last_synced instead of a hardcoded value', async () => {
    mockedGetServiceStatuses.mockResolvedValue([
      {
        name: 'Spotify',
        connected: true,
        account_email: 'a@b.c',
        library_count: 0,
        favorites_count: 0,
        playlists_count: 0,
        last_synced: sqliteTimestamp(5 * 60_000),
        credentials_invalid: false,
      },
    ])

    const wrapper = await mountStatusBar()
    await wrapper.find('.sync-status').trigger('click')
    await flushPromises()

    const text = wrapper.text()
    expect(text).toContain('Last synced: 5 min ago')
    expect(text).not.toContain('Just now')
  })
})

describe('StatusBar (Tinta frame footer)', () => {
  it('counts the connected providers that respond', async () => {
    mockedGetServiceStatuses.mockResolvedValue([
      { name: 'Qobuz', connected: true, last_synced: null },
      { name: 'Tidal', connected: true, last_synced: null },
      { name: 'Spotify', connected: false, last_synced: null },
    ] as never)
    const wrapper = await mountStatusBar()
    expect(wrapper.find('[data-testid="status-bar-network-label"]').text()).toBe('2 providers')
  })

  it('links Logs and Settings from the footer as real anchors', async () => {
    const wrapper = await mountStatusBar()
    const utilities = wrapper.find('nav[data-testid="status-bar-utilities"]')
    expect(utilities.find('a[href="/logs"]').exists()).toBe(true)
    expect(utilities.find('a[href="/settings"]').exists()).toBe(true)
  })

  it('opens the full menu from More in the narrow-window tab bar', async () => {
    const wrapper = await mountStatusBar()
    const tabs = wrapper.find('[data-testid="mobile-tab-bar"]')
    expect(tabs.findAll('a').map((a) => a.attributes('href'))).toEqual(['/dashboard', '/library', '/playlists', '/downloads'])
    await tabs.find('[data-testid="mobile-tab-more"]').trigger('click')
    expect(wrapper.emitted('open-nav')).toHaveLength(1)
  })

  it('opens Background Processes when the global progress bar asks for it', async () => {
    const wrapper = await mountStatusBar()
    window.dispatchEvent(new CustomEvent('syncify:open-background-processes'))
    await nextTick()
    expect(wrapper.find('.sync-status').attributes('aria-expanded')).toBe('true')
    wrapper.unmount()
  })

  it('uses native button elements with aria-expanded for network and storage popovers and passes axe-core', async () => {
    const drawer = document.createElement('div')
    drawer.id = 'app-nav-drawer'
    document.body.appendChild(drawer)

    const wrapper = mount(StatusBar, { attachTo: document.body })
    await flushPromises()

    const networkBtn = wrapper.get('[data-testid="status-bar-network"]')
    const storageBtn = wrapper.get('[data-testid="status-bar-storage"]')

    expect(networkBtn.element.tagName).toBe('BUTTON')
    expect(networkBtn.attributes('type')).toBe('button')
    expect(networkBtn.attributes('aria-haspopup')).toBe('dialog')
    expect(networkBtn.attributes('aria-expanded')).toBe('false')

    expect(storageBtn.element.tagName).toBe('BUTTON')
    expect(storageBtn.attributes('type')).toBe('button')
    expect(storageBtn.attributes('aria-haspopup')).toBe('dialog')
    expect(storageBtn.attributes('aria-expanded')).toBe('false')

    await networkBtn.trigger('click')
    await nextTick()
    expect(networkBtn.attributes('aria-expanded')).toBe('true')

    await storageBtn.trigger('click')
    await nextTick()
    expect(storageBtn.attributes('aria-expanded')).toBe('true')
    expect(networkBtn.attributes('aria-expanded')).toBe('false')

    const results = await axe.run(wrapper.element as HTMLElement, {
      runOnly: ['button-name', 'nested-interactive', 'aria-valid-attr', 'aria-valid-attr-value', 'aria-allowed-attr'],
    })
    expect(results.violations).toEqual([])
    wrapper.unmount()
    drawer.remove()
  })
})

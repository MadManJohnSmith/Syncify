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
import { nextTick, ref } from 'vue'
import axe from 'axe-core'

const routerPush = vi.fn()
const mockPlayerState = {
  current: ref<Record<string, unknown> | null>(null),
  positionSec: ref(0),
  durationSec: ref(0),
  volume: ref(1),
  muted: ref(false),
  setVolume: vi.fn((v: number) => {
    mockPlayerState.volume.value = v
  }),
  setMuted: vi.fn((m: boolean) => {
    mockPlayerState.muted.value = m
  }),
  restoreFromPersistence: vi.fn().mockResolvedValue(undefined),
}

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: routerPush }),
}))

vi.mock('../../api/storage', () => ({
  getStorageStats: vi.fn().mockResolvedValue({
    used_bytes: 1024 * 1024 * 1024,
    total_bytes: 1024 * 1024 * 1024 * 10,
    available_bytes: 1024 * 1024 * 1024 * 9,
    path: '/tmp/music',
    breakdown: [],
  }),
  invalidateStorageStatsCache: vi.fn(),
}))

vi.mock('../../api/accounts', () => ({
  getServiceStatuses: vi.fn().mockResolvedValue([]),
  syncService: vi.fn().mockResolvedValue({ service: 'qobuz', success: true, message: 'ok', errors: [] }),
}))

vi.mock('../../api/settings', () => ({
  saveSetting: vi.fn().mockResolvedValue(undefined),
}))

vi.mock('../../composables/usePlayer', () => ({
  usePlayer: () => mockPlayerState,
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
import { getServiceStatuses, syncService } from '../../api/accounts'
import { getStorageStats, type StorageStats } from '../../api/storage'
import { emitMockEvent, mockInvoke } from '../../__tests__/setup'
import { TauriEvents } from '../../api/tauri'

const mockedGetServiceStatuses = vi.mocked(getServiceStatuses)
const mockedSyncService = vi.mocked(syncService)
const mockedGetStorageStats = vi.mocked(getStorageStats)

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
  routerPush.mockReset()
  mockPlayerState.current.value = null
  mockPlayerState.positionSec.value = 0
  mockPlayerState.durationSec.value = 0
  mockPlayerState.volume.value = 1
  mockPlayerState.muted.value = false
  mockPlayerState.setVolume.mockClear()
  mockPlayerState.setMuted.mockClear()
  mockedGetServiceStatuses.mockResolvedValue([])
  mockedSyncService.mockReset()
  mockedSyncService.mockResolvedValue({ service: 'qobuz', success: true, message: 'ok', errors: [] } as never)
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

  it('does not re-render StatusBar on download progress ticks while updating formatted speed inside the open network popover', async () => {
    let statusBarUpdates = 0
    const wrapper = mount(StatusBar, {
      global: {
        mixins: [{
          updated() {
            if (this.$?.type === StatusBar) {
              statusBarUpdates += 1
            }
          },
        }],
      },
    })
    await flushPromises()
    statusBarUpdates = 0

    // Ticks while network popover is closed must not re-render StatusBar
    for (let i = 1; i <= 5; i += 1) {
      emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
        queue_id: i,
        status: 'downloading',
        progress_percent: i * 10,
        instant_kbps: 200 * i,
        terminal: false,
      })
      await nextTick()
    }
    expect(statusBarUpdates).toBe(0)

    // Opening the network popover renders once and displays latest formatted speed (1000 KB/s)
    await wrapper.find('[data-testid="status-bar-network"]').trigger('click')
    await nextTick()
    expect(wrapper.text()).toContain('1000 KB/s')

    // Reset counter after popover open; live speed ticks must not re-render StatusBar itself
    statusBarUpdates = 0
    emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
      queue_id: 2,
      status: 'downloading',
      progress_percent: 65,
      instant_kbps: 2048,
      terminal: false,
    })
    await nextTick()
    expect(wrapper.text()).toContain('2.0 MB/s')
    expect(statusBarUpdates).toBe(0)

    // Terminal tick resets speed to em dash without re-rendering StatusBar
    emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
      queue_id: 2,
      status: 'complete',
      terminal: true,
    })
    await nextTick()
    expect(wrapper.text()).toContain('—')
    expect(statusBarUpdates).toBe(0)
  })

  it('does not re-render StatusBar across 20 consecutive playback clock ticks while updating StatusBarClock', async () => {
    mockPlayerState.current.value = { id: 1, title: 'Track', artist: 'Artist' }
    mockPlayerState.durationSec.value = 200
    mockPlayerState.positionSec.value = 1

    let statusBarUpdates = 0
    const wrapper = mount(StatusBar, {
      global: {
        mixins: [{
          updated() {
            if (this.$?.type === StatusBar) {
              statusBarUpdates += 1
            }
          },
        }],
      },
    })
    await flushPromises()
    expect(wrapper.find('[data-testid="status-bar-time"]').text()).toBe('0:01 / 3:20')
    statusBarUpdates = 0

    for (let i = 1; i <= 20; i += 1) {
      mockPlayerState.positionSec.value = 1 + i * 0.25
      await nextTick()
    }

    expect(statusBarUpdates).toBe(0)
    expect(wrapper.find('[data-testid="status-bar-time"]').text()).toBe('0:06 / 3:20')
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

  it('exposes aria-pressed and a stable Mute label on the status bar mute toggle', async () => {
    const drawer = document.createElement('div')
    drawer.id = 'app-nav-drawer'
    document.body.appendChild(drawer)

    mockPlayerState.current.value = {
      id: 1,
      title: 'Blue in Green',
      artist: 'Miles Davis',
      album: 'Kind of Blue',
      durationSec: 327,
    }
    const wrapper = mount(StatusBar, { attachTo: document.body })
    await flushPromises()

    const muteBtn = wrapper.get('[data-testid="status-bar-volume"]')
    expect(muteBtn.attributes('aria-label')).toBe('Mute')
    expect(muteBtn.attributes('aria-pressed')).toBe('false')

    await muteBtn.trigger('click')
    await nextTick()
    expect(muteBtn.attributes('aria-label')).toBe('Mute')
    expect(muteBtn.attributes('aria-pressed')).toBe('true')

    await muteBtn.trigger('click')
    await nextTick()
    expect(muteBtn.attributes('aria-label')).toBe('Mute')
    expect(muteBtn.attributes('aria-pressed')).toBe('false')

    // Setting volume to 0 also reflects silent state via aria-pressed="true"
    mockPlayerState.volume.value = 0
    await nextTick()
    expect(muteBtn.attributes('aria-pressed')).toBe('true')
    expect(muteBtn.attributes('aria-label')).toBe('Mute')

    const results = await axe.run(wrapper.element as HTMLElement, {
      runOnly: ['button-name', 'nested-interactive', 'aria-valid-attr', 'aria-valid-attr-value', 'aria-allowed-attr'],
    })
    expect(results.violations).toEqual([])
    wrapper.unmount()
    drawer.remove()
  })

  it('hides the status bar FavoriteButton at lg and wider viewports to avoid duplicating the sidebar heart', async () => {
    mockPlayerState.current.value = {
      id: 42,
      title: 'Midnight City',
      artist: 'M83',
      album: 'Hurry Up, We Are Dreaming',
      durationSec: 243,
    }
    const wrapper = await mountStatusBar()
    const favorite = wrapper.get('[data-testid="favorite-button"]')
    expect(favorite.classes()).toContain('lg:hidden')
  })

  it('mounts AudioOutputDeviceSwitcher beside volume in StatusBar with upward statusbar popover, Escape focus return, and disconnected fallback', async () => {
    const initialState = {
      devices: [
        { id: 'alsa:default', name: 'Built-in Speakers', is_default: true },
        { id: 'alsa:usb-dac', name: 'Schiit Modi USB DAC', is_default: false },
      ],
      selected_device_id: null,
      selected_device_name: null,
      active_device_id: 'alsa:default',
      active_device_name: 'Built-in Speakers',
      using_default: true,
      fallback_reason: null,
    }
    const switchedState = {
      devices: initialState.devices,
      selected_device_id: 'alsa:usb-dac',
      selected_device_name: 'Schiit Modi USB DAC',
      active_device_id: 'alsa:usb-dac',
      active_device_name: 'Schiit Modi USB DAC',
      using_default: false,
      fallback_reason: null,
    }
    let listCalls = 0
    const setCalls: Array<string | null> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_favorite_ids') return []
      if (cmd === 'player_list_output_devices') {
        listCalls += 1
        return initialState
      }
      if (cmd === 'player_set_output_device') {
        setCalls.push((args as { deviceId: string | null }).deviceId)
        return switchedState
      }
      return null
    })

    mockPlayerState.current.value = {
      id: 7,
      title: 'Midnight City',
      artist: 'M83',
      album: 'Hurry Up, We Are Dreaming',
      durationSec: 243,
    }
    const wrapper = mount(StatusBar, { attachTo: document.body })
    await flushPromises()

    const trigger = wrapper.get('[data-testid="status-bar-output-device-trigger"]')
    const volume = wrapper.get('[data-testid="status-bar-volume"]')
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(trigger.classes()).toContain('target-min')
    expect(trigger.element.compareDocumentPosition(volume.element) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()

    await trigger.trigger('click')
    await flushPromises()

    expect(listCalls).toBe(1)
    expect(trigger.attributes('aria-expanded')).toBe('true')
    const popover = wrapper.get('[data-testid="status-bar-output-device-popover"]')
    expect(popover.attributes('role')).toBe('menu')
    expect(popover.classes()).toContain('right-0')
    expect(popover.get('[data-testid="output-option-alsa:usb-dac"]').text()).toContain('Schiit Modi USB DAC')

    await popover.trigger('keydown', { key: 'Escape' })
    await flushPromises()
    expect(wrapper.find('[data-testid="status-bar-output-device-popover"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger.element)

    await trigger.trigger('click')
    await flushPromises()
    expect(listCalls).toBe(2)

    await wrapper.get('[data-testid="output-option-alsa:usb-dac"]').trigger('click')
    await flushPromises()
    expect(setCalls).toEqual(['alsa:usb-dac'])
    expect(wrapper.find('[data-testid="status-bar-output-device-popover"]').exists()).toBe(false)
    expect(trigger.attributes('aria-label')).toBe('Audio output: Schiit Modi USB DAC (custom device)')

    // Disconnected saved device renders friendly label + fallback banner without raw hardware ID
    mockInvoke((cmd) => {
      if (cmd === 'get_favorite_ids') return []
      if (cmd === 'player_list_output_devices') {
        return {
          devices: [{ id: 'alsa:default', name: 'Built-in Speakers', is_default: true }],
          selected_device_id: 'alsa:raw-hw-id-001',
          selected_device_name: 'Schiit Modi USB DAC',
          active_device_id: 'alsa:default',
          active_device_name: 'Built-in Speakers',
          using_default: true,
          fallback_reason: 'Saved output device is unavailable; fell back to system default.',
        }
      }
      return null
    })
    await trigger.trigger('click')
    await flushPromises()

    const disconnected = wrapper.get('[data-testid="output-option-disconnected"]')
    expect(disconnected.text()).toContain('Schiit Modi USB DAC (disconnected)')
    expect(disconnected.text()).not.toContain('alsa:raw-hw-id-001')
    expect(wrapper.get('[data-testid="status-bar-output-device-fallback"]').text()).toBe(
      'Saved output device is unavailable; fell back to system default.',
    )

    wrapper.unmount()
  })
})

describe('StatusBar Background Processes popover actions', () => {
  it('routes active running sync button to /accounts', async () => {
    const wrapper = await mountStatusBar()
    const { addTask } = useGlobalTasks()

    addTask({
      id: 'sync-qobuz',
      type: 'sync',
      name: 'Syncing Qobuz',
      service: 'Qobuz',
      status: 'running',
      progress: 45,
      current: 9,
      total: 20,
    })
    await nextTick()

    await wrapper.find('.sync-status').trigger('click')
    await nextTick()

    const actionButton = wrapper.find('.status-popover button.w-full')
    expect(actionButton.text()).toBe('Manage Sync in Accounts')

    await actionButton.trigger('click')
    await flushPromises()

    expect(routerPush).toHaveBeenCalledWith('/accounts')
    expect(wrapper.find('.status-popover').exists()).toBe(false)
  })

  it('routes paused background process button to /accounts', async () => {
    const wrapper = await mountStatusBar()
    const { addTask } = useGlobalTasks()

    addTask({
      id: 'sync-tidal',
      type: 'sync',
      name: 'Syncing Tidal',
      service: 'Tidal',
      status: 'paused',
      progress: 50,
    })
    await nextTick()

    await wrapper.find('.sync-status').trigger('click')
    await nextTick()

    const actionButton = wrapper.find('.status-popover button.w-full')
    expect(actionButton.text()).toBe('Open Accounts')

    await actionButton.trigger('click')
    await flushPromises()

    expect(routerPush).toHaveBeenCalledWith('/accounts')
    expect(wrapper.find('.status-popover').exists()).toBe(false)
  })

  it('retries failed sync tasks newest-first via retryTask without navigating when retry succeeds', async () => {
    const wrapper = await mountStatusBar()
    const { addTask, updateTask } = useGlobalTasks()

    addTask({
      id: 'sync-tidal',
      type: 'sync',
      name: 'Syncing Tidal',
      status: 'failed',
      progress: 10,
      accountId: 1,
      error: 'Old failure',
    })
    updateTask('sync-tidal', { startedAt: 1000 })
    addTask({
      id: 'sync-qobuz',
      type: 'sync',
      name: 'Syncing Qobuz',
      status: 'failed',
      progress: 30,
      accountId: 4,
      error: 'Qobuz timeout',
    })
    updateTask('sync-qobuz', { startedAt: 2000 })
    await nextTick()

    await wrapper.find('.sync-status').trigger('click')
    await nextTick()

    const actionButton = wrapper.find('[data-testid="status-bar-retry-sync"]')
    expect(actionButton.text()).toBe('Retry Sync')

    await actionButton.trigger('click')
    await flushPromises()

    expect(mockedSyncService).toHaveBeenNthCalledWith(1, 'qobuz', 4)
    expect(mockedSyncService).toHaveBeenNthCalledWith(2, 'tidal', 1)
    expect(routerPush).not.toHaveBeenCalled()
    expect(wrapper.find('.status-popover').exists()).toBe(false)
  })

  it('falls back to /accounts when retryTask returns false for a failed sync task', async () => {
    mockedSyncService.mockResolvedValueOnce({ service: 'qobuz', success: false, message: 'failed', errors: ['boom'] } as never)
    const wrapper = await mountStatusBar()
    const { addTask } = useGlobalTasks()

    addTask({
      id: 'sync-qobuz',
      type: 'sync',
      name: 'Syncing Qobuz',
      status: 'failed',
      progress: 30,
      accountId: 4,
      error: 'Qobuz timeout',
    })
    await nextTick()

    await wrapper.find('.sync-status').trigger('click')
    await nextTick()

    const actionButton = wrapper.find('[data-testid="status-bar-retry-sync"]')
    expect(actionButton.text()).toBe('Retry Sync')

    await actionButton.trigger('click')
    await flushPromises()

    expect(mockedSyncService).toHaveBeenCalledWith('qobuz', 4)
    expect(routerPush).toHaveBeenCalledWith('/accounts')
    expect(wrapper.find('.status-popover').exists()).toBe(false)
  })

  it('shows "Reconnect in Accounts" and navigates to /accounts for requires_auth sync tasks', async () => {
    const wrapper = await mountStatusBar()
    const { addTask } = useGlobalTasks()

    addTask({
      id: 'sync-tidal',
      type: 'sync',
      name: 'Syncing Tidal',
      status: 'requires_auth',
      progress: 0,
      error: 'Session expired',
    })
    await nextTick()

    await wrapper.find('.sync-status').trigger('click')
    await nextTick()

    const actionButton = wrapper.find('[data-testid="status-bar-reconnect"]')
    expect(actionButton.text()).toBe('Reconnect in Accounts')

    await actionButton.trigger('click')
    await flushPromises()

    expect(mockedSyncService).not.toHaveBeenCalled()
    expect(routerPush).toHaveBeenCalledWith('/accounts')
    expect(wrapper.find('.status-popover').exists()).toBe(false)
  })

  it('shows only Dismiss when error state is caused by a failed non-sync background task', async () => {
    const wrapper = await mountStatusBar()
    const { addTask, allTasks } = useGlobalTasks()

    addTask({
      id: 'metadata-1',
      type: 'metadata',
      name: 'Enriching metadata',
      status: 'failed',
      progress: 20,
      error: 'Provider unavailable',
    })
    await nextTick()

    await wrapper.find('.sync-status').trigger('click')
    await nextTick()

    expect(wrapper.find('[data-testid="status-bar-retry-sync"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="status-bar-reconnect"]').exists()).toBe(false)
    const dismissButton = wrapper.find('[data-testid="status-bar-dismiss-failed"]')
    expect(dismissButton.text()).toBe('Dismiss')

    await dismissButton.trigger('click')
    await flushPromises()

    expect(mockedSyncService).not.toHaveBeenCalled()
    expect(routerPush).not.toHaveBeenCalled()
    expect(allTasks.value).toHaveLength(0)
    expect(wrapper.find('.status-popover').exists()).toBe(false)
  })
})

describe('StatusBar storage polling guards', () => {
  const defaultStats: StorageStats = {
    used_bytes: 1024 * 1024 * 1024,
    total_bytes: 1024 * 1024 * 1024 * 10,
    available_bytes: 1024 * 1024 * 1024 * 9,
    path: '/tmp/music',
    breakdown: [],
  }

  function setDocumentHidden(hidden: boolean) {
    Object.defineProperty(document, 'hidden', {
      configurable: true,
      get: () => hidden,
    })
  }

  it('skips 60s timer polls while document.hidden is true and refreshes on visibilitychange when stale', async () => {
    vi.useFakeTimers()
    setDocumentHidden(false)
    mockedGetStorageStats.mockReset()
    mockedGetStorageStats.mockResolvedValue(defaultStats)

    try {
      const wrapper = await mountStatusBar()
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(1)

      // Hide the window and advance past multiple 60s polling intervals.
      setDocumentHidden(true)
      await vi.advanceTimersByTimeAsync(180_000)
      await flushPromises()
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(1)

      // Return window to foreground: stale state triggers one guarded refresh.
      setDocumentHidden(false)
      document.dispatchEvent(new Event('visibilitychange'))
      await flushPromises()
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(2)

      // Another visibilitychange immediately after (not stale) does not re-fetch.
      document.dispatchEvent(new Event('visibilitychange'))
      await flushPromises()
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(2)

      wrapper.unmount()
    } finally {
      setDocumentHidden(false)
      vi.useRealTimers()
    }
  })

  it('prevents overlapping getStorageStats calls while a previous fetch is still pending', async () => {
    vi.useFakeTimers()
    setDocumentHidden(false)
    mockedGetStorageStats.mockReset()

    let resolveSecond!: (value: StorageStats) => void
    const pendingSecond = new Promise<StorageStats>((resolve) => {
      resolveSecond = resolve
    })

    mockedGetStorageStats
      .mockResolvedValueOnce(defaultStats)
      .mockReturnValueOnce(pendingSecond)
      .mockResolvedValue(defaultStats)

    try {
      const wrapper = await mountStatusBar()
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(1)

      // Trigger a slow timer poll (call #2 stays pending).
      await vi.advanceTimersByTimeAsync(60_000)
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(2)

      // Another timer tick AND opening the storage popover while #2 is still pending must not overlap.
      await vi.advanceTimersByTimeAsync(60_000)
      await wrapper.find('.storage-info').trigger('click')
      await nextTick()
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(2)

      // Once #2 resolves, the next 60s poll proceeds normally.
      resolveSecond(defaultStats)
      await flushPromises()
      await vi.advanceTimersByTimeAsync(60_000)
      await flushPromises()
      expect(mockedGetStorageStats).toHaveBeenCalledTimes(3)

      wrapper.unmount()
    } finally {
      setDocumentHidden(false)
      vi.useRealTimers()
    }
  })
})


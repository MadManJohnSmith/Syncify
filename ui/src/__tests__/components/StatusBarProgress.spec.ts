/**
 * R18 + BP-02/BP-03: el panel inferior muestra progreso individual solo de
 * procesos en segundo plano. La tercera barra de progreso ya no existe.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import StatusBar from '@/components/StatusBar.vue'
import { useGlobalTasks, resetGlobalTasks } from '@/composables/useGlobalTasks'
import { useEventBus } from '@/composables/useEventBus'
import { usePlayer } from '@/composables/usePlayer'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn() }),
  useRoute: () => ({ query: {}, params: {} }),
}))

async function mountBar() {
  const wrapper = mount(StatusBar)
  await flushPromises()
  return wrapper
}

describe('StatusBar: background process detail (R18 + BP-02/BP-03)', () => {
  beforeEach(() => {
    resetMocks()
    resetGlobalTasks()
    useEventBus().offAll()
  })

  afterEach(() => {
    resetGlobalTasks()
    useEventBus().offAll()
  })

  it('excludes downloads from the background panel and removes the third global bar', async () => {
    const { addTask } = useGlobalTasks()
    addTask({
      id: 'download-1',
      type: 'download',
      name: 'Downloading album',
      status: 'running',
      progress: 80,
      current: 8,
      total: 10,
    })
    addTask({
      id: 'sync-2',
      type: 'sync',
      name: 'Syncing Tidal',
      status: 'running',
      progress: 10,
      current: 10,
      total: 100,
    })

    const wrapper = await mountBar()
    expect(wrapper.findAll('[role="progressbar"]').map((el) => el.attributes('aria-label'))).toEqual(['Storage usage'])
    expect(wrapper.find('.sync-status').text()).toContain('10%')
    expect(wrapper.find('.sync-status').text()).not.toContain('80%')
    await wrapper.find('.sync-status').trigger('click')
    await flushPromises()
    const popover = wrapper.find('.status-popover')
    expect(wrapper.find('.status-bar').classes()).toContain('z-[160]')
    await wrapper.setProps({ overlayActive: true })
    expect(wrapper.find('.status-bar').classes()).toContain('z-0')
    expect(wrapper.find('.status-bar').classes()).not.toContain('z-[160]')
    expect(popover.text()).toContain('Syncing Tidal')
    expect(popover.text()).not.toContain('Downloading album')
  })

  it('un aviso de descarga no repinta la barra con un sync en marcha (#753)', async () => {
    const { addTask, initEventListeners } = useGlobalTasks()
    initEventListeners()
    addTask({ id: 'sync-2', type: 'sync', name: 'Syncing Tidal', status: 'running', progress: 10, current: 10, total: 100 })
    let updates = 0
    mount(StatusBar, { global: { mixins: [{ updated() { updates += 1 } }] } })
    await flushPromises()
    updates = 0

    for (let i = 0; i < 12; i += 1) {
      emitMockEvent('syncify:download_progress', { queue_id: 1 + (i % 3), status: 'downloading', progress_percent: i })
      await flushPromises()
    }

    expect(updates).toBe(0)
  })
})

describe('StatusBar: native buttons, popover close labels, and focus-visible (WCAG 2.2 SC 2.1.1 / 2.4.7 / 4.1.2)', () => {
  beforeEach(() => {
    resetMocks()
    resetGlobalTasks()
    useEventBus().offAll()
    usePlayer().stop()
  })

  afterEach(() => {
    resetGlobalTasks()
    useEventBus().offAll()
    usePlayer().stop()
  })

  it('uses native <button type="button"> for network-status and storage-info and labels all three popover close buttons', async () => {
    const wrapper = await mountBar()

    // Background processes popover close button
    await wrapper.get('.sync-status').trigger('click')
    await flushPromises()
    const closeSync = wrapper.get('button[aria-label="Close background processes"]')
    expect(closeSync.attributes('type')).toBe('button')
    await closeSync.trigger('click')
    await flushPromises()
    expect(wrapper.find('button[aria-label="Close background processes"]').exists()).toBe(false)

    // Network status trigger is a native <button type="button">
    const networkTrigger = wrapper.get('[data-testid="status-bar-network"]')
    expect(networkTrigger.element.tagName).toBe('BUTTON')
    expect(networkTrigger.attributes('type')).toBe('button')
    expect(networkTrigger.attributes('aria-expanded')).toBe('false')
    await networkTrigger.trigger('click')
    await flushPromises()
    expect(networkTrigger.attributes('aria-expanded')).toBe('true')
    const closeNetwork = wrapper.get('button[aria-label="Close network status"]')
    expect(closeNetwork.attributes('type')).toBe('button')
    await closeNetwork.trigger('click')
    await flushPromises()
    expect(networkTrigger.attributes('aria-expanded')).toBe('false')

    // Storage info trigger is a native <button type="button">
    const storageTrigger = wrapper.get('[data-testid="status-bar-storage"]')
    expect(storageTrigger.element.tagName).toBe('BUTTON')
    expect(storageTrigger.attributes('type')).toBe('button')
    expect(storageTrigger.attributes('aria-expanded')).toBe('false')
    await storageTrigger.trigger('click')
    await flushPromises()
    expect(storageTrigger.attributes('aria-expanded')).toBe('true')
    const closeStorage = wrapper.get('button[aria-label="Close storage details"]')
    expect(closeStorage.attributes('type')).toBe('button')
    await closeStorage.trigger('click')
    await flushPromises()
    expect(storageTrigger.attributes('aria-expanded')).toBe('false')

    wrapper.unmount()
  })

  it('renders a focus-visible ring indicator on status-bar-track-info', async () => {
    const player = usePlayer()
    player.current.value = { id: 1, title: 'Starboy', artist: 'The Weeknd', album: 'Starboy' }
    const wrapper = await mountBar()

    const trackInfo = wrapper.get('[data-testid="status-bar-track-info"]')
    expect(trackInfo.element.tagName).toBe('BUTTON')
    expect(trackInfo.attributes('type')).toBe('button')
    expect(trackInfo.classes()).toContain('focus-visible:ring-2')

    wrapper.unmount()
  })

  it('renders connected, checking, reconnect, blocked, and disconnected states with shared descriptor tones and icons', async () => {
    mockInvoke((command) => {
      if (command === 'get_service_statuses') {
        return [
          { name: 'spotify', connected: true, credentials_invalid: false, invalid_reason: null },
          { name: 'qobuz', connected: true, credentials_invalid: true, invalid_reason: 'check_pending' },
          { name: 'tidal', connected: true, credentials_invalid: true, invalid_reason: 'account_blocked' },
          { name: 'soundcloud', connected: true, credentials_invalid: true, invalid_reason: null },
          { name: 'deezer', connected: false, credentials_invalid: false, invalid_reason: null },
        ]
      }
      if (command === 'get_storage_stats') return { used_bytes: 0, total_bytes: 0, available_bytes: 0 }
      if (command === 'get_download_settings') return { download_path: '' }
      return []
    })

    const wrapper = await mountBar()
    await wrapper.get('[data-testid="status-bar-network"]').trigger('click')
    await flushPromises()

    const expectRow = (name: string, state: string, tone: string, textClass: string, icon: string, label: string) => {
      const row = wrapper.get(`[data-testid="status-bar-service-${name}"]`)
      expect(row.attributes('data-connection-state')).toBe(state)
      const statusEl = row.get(`[data-tone="${tone}"]`)
      expect(statusEl.classes()).toContain(textClass)
      expect(statusEl.get('.app-icon').text()).toBe(icon)
      expect(statusEl.text()).toContain(label)
    }

    expectRow('spotify', 'connected', 'ok', 'text-ok', 'check_circle', 'Connected')
    expectRow('qobuz', 'checking', 'warn', 'text-warn', 'hourglass_top', 'Checking account')
    expectRow('tidal', 'blocked', 'error', 'text-error', 'block', 'Account blocked')
    expectRow('soundcloud', 'reconnect', 'error', 'text-error', 'key', 'Reconnect required')
    expectRow('deezer', 'disconnected', 'neutral', 'text-ink-2', 'link_off', 'Not connected')

    wrapper.unmount()
  })
})

/**
 * R18 + BP-02/BP-03: el panel inferior muestra progreso individual solo de
 * procesos en segundo plano. La tercera barra de progreso ya no existe.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import StatusBar from '@/components/StatusBar.vue'
import { useGlobalTasks, resetGlobalTasks } from '@/composables/useGlobalTasks'
import { useEventBus } from '@/composables/useEventBus'
import { resetMocks, emitMockEvent } from '../setup'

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

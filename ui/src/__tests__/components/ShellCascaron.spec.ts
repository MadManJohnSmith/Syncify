// Ola 1 shell: regressions for drawer, full-width header/progress, background-only
// progress, no Help/FAB/pill/collapse, and player-aware Settings in the footer.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import App from '@/App.vue'
import StatusBar from '@/components/StatusBar.vue'
import { useGlobalTasks, resetGlobalTasks } from '@/composables/useGlobalTasks'
import { usePlayer } from '@/composables/usePlayer'
import { mockInvoke, resetMocks } from '../setup'

const track = { id: 42, title: 'Nocturne', artist: 'Chopin', album: 'Piano Works', coverUrl: null }

function stubBackend() {
  mockInvoke((cmd: string) => {
    if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
    if (cmd === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
    if (cmd === 'get_storage_stats') return { used_bytes: 0, total_bytes: 0, free_bytes: 0, breakdown: [] }
    if (cmd === 'get_service_statuses' || cmd === 'get_accounts') return []
    return []
  })
}

function mountApp() {
  return mount(App, { global: { stubs: {
    RouterView: true,
    RouterLink: {
      name: 'RouterLinkStub',
      // UI-CORR-4: `$attrs` se reenvía a mano y `to` se re-expone como
      // atributo, para que los data-testid y el destino de cada enlace lleguen
      // al DOM; sin ellos no se puede distinguir qué enlace es cuál (tests del
      // lateral colapsado). `inheritAttrs: false` evita que Vue intente además
      // aplicarlos al componente raíz del stub.
      inheritAttrs: false,
      props: ['to', 'title'],
      template: '<a :to="to" :title="title" class="router-link-stub" v-bind="$attrs"><slot /></a>',
    },
    StatusBar: { props: ['overlayActive'], template: '<div data-testid="footer-stub" :data-overlay-active="overlayActive" />' },
    ToastNotifications: true, CommandPalette: true, KeyboardShortcuts: true,
    OnboardingWizard: true,
  } } })
}

describe('Ola 1 — cascarón', () => {
  beforeEach(() => {
    resetMocks()
    resetGlobalTasks()
    usePlayer().stop()
    localStorage.clear()
    stubBackend()
  })
  afterEach(() => {
    resetGlobalTasks()
    usePlayer().stop()
  })

  it('collapses the sidebar, persists it, and restores it from localStorage on remount', async () => {
    const wrapper = mountApp()
    await flushPromises()
    const sidebar = wrapper.find('[data-testid="nav-drawer"]')
    expect(sidebar.classes()).toContain('w-64')
    expect(sidebar.text()).toContain('Library')

    await wrapper.find('[data-testid="nav-drawer-toggle"]').trigger('click')
    await flushPromises()

    const collapsed = wrapper.find('[data-testid="nav-drawer"]')
    expect(collapsed.classes()).toContain('w-[72px]')
    // Solo iconos: las etiquetas desaparecen, la navegacion sigue ahi.
    expect(collapsed.text()).not.toContain('Library')
    expect(collapsed.find('[title="Library"]').exists()).toBe(true)
    expect(localStorage.getItem('syncify.sidebarCollapsed.v1')).toBe('true')

    // El botón de la cabecera del lateral vuelve a expandir.
    const toggle = wrapper.find('[data-testid="nav-drawer-toggle"]')
    expect(toggle.attributes('aria-expanded')).toBe('false')

    // Remontar restaura el estado colapsado desde localStorage.
    wrapper.unmount()
    const remounted = mountApp()
    await flushPromises()
    const restored = remounted.find('[data-testid="nav-drawer"]')
    expect(restored.exists()).toBe(true)
    expect(restored.classes()).toContain('w-[72px]')
    expect(restored.text()).not.toContain('Library')

    const restoredToggle = remounted.find('[data-testid="nav-drawer-toggle"]')
    await restoredToggle.trigger('click')
    await flushPromises()
    expect(remounted.find('[data-testid="nav-drawer"]').classes()).toContain('w-64')
    expect(localStorage.getItem('syncify.sidebarCollapsed.v1')).toBe('false')
    remounted.unmount()
  })

  it('shows progress only for user-activated background tasks and never renders the pill, Help or FAB', async () => {
    const { addTask } = useGlobalTasks()
    addTask({ id: 'download-1', type: 'download', name: 'Downloading album', status: 'running', progress: 40, total: 100 })
    const wrapper = mountApp()
    await flushPromises()
    expect(wrapper.find('[data-testid="global-progress-bar"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="global-progress-indeterminate"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="global-progress-summary"]').exists()).toBe(false)
    expect(wrapper.find('.quick-actions-fab').exists()).toBe(false)
    expect(wrapper.find('header .tasks-dropdown').exists()).toBe(false)
    // BP-05: the automatic background enrichment worker does NOT paint the bar.
    addTask({ id: 'metadata-1', type: 'metadata', name: 'MusicBrainz', status: 'running', progress: 25, total: 100, origin: 'auto' })
    await flushPromises()
    expect(wrapper.find('[data-testid="global-progress-bar"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="global-progress-indeterminate"]').exists()).toBe(false)
    // A user-initiated sync still does.
    addTask({ id: 'sync-1', type: 'sync', name: 'Syncing Spotify', status: 'running', progress: 25, total: 100 })
    await flushPromises()
    expect(wrapper.find('[data-testid="global-progress-bar"]').attributes('style')).toContain('width: 25%')
    expect(wrapper.find('header').text()).not.toContain('MusicBrainz')
    expect(wrapper.find('[data-testid="global-progress-summary"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('groups the sidebar like the Tinta frame and keeps Logs and Settings out of it', async () => {
    const wrapper = mountApp()
    await flushPromises()
    const sidebar = wrapper.find('[data-testid="nav-drawer"]')
    expect(sidebar.find('[data-testid="nav-group-collection"]').text()).toContain('Collection')
    expect(sidebar.find('[data-testid="nav-group-transfer"]').text()).toContain('Sync & Transfer')
    expect(sidebar.find('[data-testid="nav-group-enrichment"]').text()).toContain('Enrichment')
    expect(sidebar.find('[to="/settings"]').exists()).toBe(false)
    expect(sidebar.find('[to="/logs"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('opens the background processes from the progress bar', async () => {
    const wrapper = mountApp()
    await flushPromises()
    const heard = vi.fn()
    window.addEventListener('syncify:open-background-processes', heard)
    await wrapper.find('[data-testid="global-progress"]').trigger('click')
    window.removeEventListener('syncify:open-background-processes', heard)
    expect(heard).toHaveBeenCalledTimes(1)
    wrapper.unmount()
  })
})

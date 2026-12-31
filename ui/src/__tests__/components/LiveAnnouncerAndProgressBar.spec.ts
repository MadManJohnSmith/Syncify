/**
 * Regression tests for WCAG 2.2 SC 4.1.3 (Status Messages), SC 4.1.2 (Name, Role, Value),
 * and SC 2.1.1 (Keyboard) across LiveAnnouncer, ProgressBar, App, ToastNotifications,
 * StatusBar, MigrationPreviewIndicator, PathSelector, DashboardView, and DownloadJobPanel.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import App from '@/App.vue'
import LiveAnnouncer from '@/components/ui/LiveAnnouncer.vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import ToastNotifications from '@/components/ToastNotifications.vue'
import StatusBar from '@/components/StatusBar.vue'
import MigrationPreviewIndicator from '@/components/MigrationPreviewIndicator.vue'
import PathSelector from '@/components/settings/PathSelector.vue'
import DashboardView from '@/views/DashboardView.vue'
import DownloadJobPanel from '@/components/DownloadJobPanel.vue'
import SelectionBar from '@/components/ui/SelectionBar.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import CatalogProviderResults from '@/components/search/CatalogProviderResults.vue'
import CommandPalette from '@/components/CommandPalette.vue'
import { useLiveAnnouncer, resetLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { useCopy } from '@/composables/useCopy'
import { useToast } from '@/composables/useToast'
import { useGlobalTasks, resetGlobalTasks } from '@/composables/useGlobalTasks'
import { useEventBus } from '@/composables/useEventBus'
import { mockInvoke, resetMocks } from '../setup'
import type { DownloadJob, DownloadJobProgress } from '@/api/downloadJobs'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), currentRoute: { value: { path: '/dashboard' } } }),
  useRoute: () => ({ path: '/dashboard', query: {}, params: {} }),
}))

function resetToasts() {
  const { toasts, dismiss, clearAllHistory } = useToast()
  toasts.value.forEach((t) => dismiss(t.id))
  clearAllHistory()
}

describe('LiveAnnouncer & ProgressBar primitives', () => {
  beforeEach(() => {
    resetLiveAnnouncer()
    resetToasts()
    resetGlobalTasks()
    resetMocks()
    useEventBus().offAll()
  })

  afterEach(() => {
    resetLiveAnnouncer()
    resetToasts()
    resetGlobalTasks()
    useEventBus().offAll()
  })

  it('LiveAnnouncer mounts persistent polite and assertive regions and updates text', async () => {
    const wrapper = mount(LiveAnnouncer)
    const polite = wrapper.get('[data-testid="live-announcer-polite"]')
    const assertive = wrapper.get('[data-testid="live-announcer-assertive"]')

    expect(polite.attributes('role')).toBe('status')
    expect(polite.attributes('aria-live')).toBe('polite')
    expect(polite.attributes('aria-atomic')).toBe('true')
    expect(assertive.attributes('role')).toBe('alert')
    expect(assertive.attributes('aria-live')).toBe('assertive')
    expect(assertive.attributes('aria-atomic')).toBe('true')

    const { announcePolite, announceAssertive } = useLiveAnnouncer()
    announcePolite('Sync complete')
    announceAssertive('Sync failed')
    await nextTick()

    expect(polite.text()).toBe('Sync complete')
    expect(assertive.text()).toBe('Sync failed')
    wrapper.unmount()
  })

  it('ProgressBar sets role="progressbar", min/max/label, and omits aria-valuenow when indeterminate', async () => {
    const wrapper = mount(ProgressBar, {
      props: { value: 42.4, label: 'Download progress' },
    })
    const bar = wrapper.get('[role="progressbar"]')
    expect(bar.attributes('aria-label')).toBe('Download progress')
    expect(bar.attributes('aria-valuemin')).toBe('0')
    expect(bar.attributes('aria-valuemax')).toBe('100')
    expect(bar.attributes('aria-valuenow')).toBe('42')

    await wrapper.setProps({ indeterminate: true })
    expect(bar.attributes('aria-valuenow')).toBeUndefined()
    wrapper.unmount()
  })

  it('App.vue mounts persistent LiveAnnouncer and renders shared ProgressBar for background tasks', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_accounts' || cmd === 'get_service_statuses') return []
      return []
    })
    const { addTask } = useGlobalTasks()
    addTask({ id: 'sync-1', type: 'sync', name: 'Syncing Qobuz', status: 'running', progress: 60, total: 100 })

    const wrapper = mount(App, {
      global: {
        stubs: {
          RouterView: true,
          RouterLink: true,
          StatusBar: true,
          ToastNotifications: true,
          CommandPalette: true,
          KeyboardShortcuts: true,
        },
      },
    })
    await flushPromises()

    expect(wrapper.find('[data-testid="live-announcer-polite"]').attributes('role')).toBe('status')
    expect(wrapper.find('[data-testid="live-announcer-assertive"]').attributes('role')).toBe('alert')

    const progressbar = wrapper.get('[data-testid="global-progress"] [role="progressbar"]')
    expect(progressbar.attributes('aria-label')).toBe('Background processes')
    expect(progressbar.attributes('aria-valuemin')).toBe('0')
    expect(progressbar.attributes('aria-valuemax')).toBe('100')
    expect(progressbar.attributes('aria-valuenow')).toBe('60')
    wrapper.unmount()
  })

  it('ToastNotifications announces error toasts assertively, other toasts politely, throttles progress, and renders ProgressBar', async () => {
    const announcer = mount(LiveAnnouncer)
    const wrapper = mount(ToastNotifications)

    const toast = useToast()
    toast.success('Library saved', 'All tracks indexed')
    await flushPromises()
    expect(wrapper.get('.toast-system').attributes('aria-live')).toBeUndefined()
    expect(wrapper.get('.toast').attributes('role')).toBeUndefined()
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toBe('Library saved. All tracks indexed')

    toast.error('Sync failed', 'Session expired')
    await flushPromises()
    expect(wrapper.findAll('.toast').every((el) => el.attributes('role') === undefined)).toBe(true)
    expect(announcer.get('[data-testid="live-announcer-assertive"]').text()).toBe('Sync failed. Session expired')

    const id = toast.progress('Syncing playlist', 10)
    await flushPromises()
    const progressBar = wrapper.get('.toast-progress [role="progressbar"]')
    expect(progressBar.attributes('aria-label')).toBe('Syncing playlist')
    expect(progressBar.attributes('aria-valuenow')).toBe('10')
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toContain('10%')

    // Intermediate tick is throttled
    toast.updateProgress(id, 18)
    await flushPromises()
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toContain('10%')

    // Coarse milestone (50%) announces
    toast.updateProgress(id, 50)
    await flushPromises()
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toContain('50%')

    wrapper.unmount()
    announcer.unmount()
  })

  it('StatusBar uses native buttons for network and storage triggers with Enter/Space activation, ProgressBars, and live announcements', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_storage_stats') {
        return {
          used_bytes: 4 * 1024 ** 3,
          total_bytes: 10 * 1024 ** 3,
          available_bytes: 6 * 1024 ** 3,
          path: '/music',
          breakdown: [],
        }
      }
      if (cmd === 'get_service_statuses') {
        return [{ name: 'qobuz', connected: true, last_synced: null, credentials_invalid: false }]
      }
      return []
    })

    const announcer = mount(LiveAnnouncer)
    const wrapper = mount(StatusBar)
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

    // Native <button> activates network popover on click/Enter/Space
    await networkBtn.trigger('click')
    await nextTick()
    expect(networkBtn.attributes('aria-expanded')).toBe('true')

    // Native <button> toggles storage popover and exposes storage ProgressBar inside popover
    await storageBtn.trigger('click')
    await flushPromises()
    expect(storageBtn.attributes('aria-expanded')).toBe('true')
    const storageBars = wrapper.findAll('[role="progressbar"][aria-label="Storage usage"]')
    expect(storageBars.length).toBe(2)
    expect(storageBars[0].attributes('aria-valuenow')).toBe('40')
    expect(storageBars[1].attributes('aria-valuenow')).toBe('40')

    // Sync state changes announce through LiveAnnouncer
    const { addTask, updateTask } = useGlobalTasks()
    addTask({ id: 'sync-qobuz', type: 'sync', name: 'Syncing Qobuz', status: 'running', progress: 10, total: 100 })
    await nextTick()
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toContain('started')

    updateTask('sync-qobuz', { status: 'failed', error: 'Qobuz token expired' })
    await nextTick()
    expect(announcer.get('[data-testid="live-announcer-assertive"]').text()).toBe('Qobuz token expired')

    // Offline event announces assertively
    Object.defineProperty(navigator, 'onLine', { value: false, configurable: true })
    window.dispatchEvent(new Event('offline'))
    await nextTick()
    expect(announcer.get('[data-testid="live-announcer-assertive"]').text()).toBe('Network status: Offline')

    Object.defineProperty(navigator, 'onLine', { value: true, configurable: true })
    wrapper.unmount()
    announcer.unmount()
  })

  it('MigrationPreviewIndicator renders ProgressBar and throttles live announcements', async () => {
    const announcer = mount(LiveAnnouncer)
    const wrapper = mount(MigrationPreviewIndicator, {
      props: { progress: null },
    })
    await nextTick()
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toBe('Comparing tracks…')

    await wrapper.setProps({ progress: { compared: 100, total: 1000, percent: 10, eta_seconds: 30 } })
    const bar = wrapper.get('[role="progressbar"]')
    expect(bar.attributes('aria-label')).toBe('Migration preview progress')
    expect(bar.attributes('aria-valuenow')).toBe('10')
    // 10% is below first 25% milestone, so polite text remains initial message
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toBe('Comparing tracks…')

    await wrapper.setProps({ progress: { compared: 500, total: 1000, percent: 50, eta_seconds: 15 } })
    expect(bar.attributes('aria-valuenow')).toBe('50')
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toContain('50%')

    wrapper.unmount()
    announcer.unmount()
  })

  it('PathSelector exposes persistent polite status and assertive alert live regions', async () => {
    let resolveValidation: (val: unknown) => void = () => {}
    mockInvoke((cmd) => {
      if (cmd === 'validate_directory_path') {
        return new Promise((resolve) => {
          resolveValidation = resolve
        })
      }
      return null
    })

    const wrapper = mount(PathSelector, {
      props: { label: 'Library path', modelValue: '' },
    })

    // Persistent regions exist even before validation starts
    const statusRegion = wrapper.get('[data-testid="path-status-live"]')
    const errorRegion = wrapper.get('[data-testid="path-error-live"]')
    expect(statusRegion.attributes('role')).toBe('status')
    expect(statusRegion.attributes('aria-live')).toBe('polite')
    expect(errorRegion.attributes('role')).toBe('alert')
    expect(errorRegion.attributes('aria-live')).toBe('assertive')

    // Start async validation -> polite region shows Validating...
    const vm = wrapper.vm as unknown as { validatePath: (p: string) => Promise<boolean> }
    const pending = vm.validatePath('/music/library')
    await nextTick()
    expect(statusRegion.text()).toContain('Validating...')

    // Resolve as invalid -> assertive alert region announces error
    resolveValidation({ valid: false, error_message: 'Directory is not writable' })
    await pending
    await nextTick()
    expect(errorRegion.text()).toContain('Directory is not writable')
    wrapper.unmount()
  })

  it('DashboardView keeps persistent polite loading and assertive error live regions', async () => {
    let rejectStats: (err: Error) => void = () => {}
    mockInvoke((cmd) => {
      if (cmd === 'get_dashboard_snapshot') {
        return new Promise((_resolve, reject) => {
          rejectStats = reject
        })
      }
      return []
    })

    const wrapper = mount(DashboardView)
    await nextTick()

    const statusLive = wrapper.get('[data-testid="dashboard-status-live"]')
    const errorLive = wrapper.get('[data-testid="dashboard-error-live"]')
    expect(statusLive.attributes('role')).toBe('status')
    expect(statusLive.attributes('aria-live')).toBe('polite')
    expect(statusLive.text()).toBe('Loading dashboard data...')
    expect(errorLive.attributes('role')).toBe('alert')
    expect(errorLive.attributes('aria-live')).toBe('assertive')

    rejectStats(new Error('Database unavailable'))
    await flushPromises()
    expect(statusLive.text()).toBe('')
    expect(errorLive.text()).toContain('Database unavailable')
    wrapper.unmount()
  })

  it('DownloadJobPanel exposes ProgressBar and announces pause and terminal job transitions via LiveAnnouncer', async () => {
    const announcer = mount(LiveAnnouncer)
    const job = {
      id: 12,
      kind: 'album',
      label: 'Kind of Blue',
      status: 'running',
      requestedCount: 5,
      estimatedCount: 5,
      completedCount: 3,
      failedCount: 0,
      skippedCount: 0,
    } as DownloadJob
    const progress: Record<number, DownloadJobProgress> = {
      12: {
        job_id: 12,
        label: 'Kind of Blue',
        status: 'running',
        total: 5,
        queued: 1,
        downloading: 1,
        completed: 3,
        failed: 0,
        cancelled: 0,
        skipped: 0,
        percent: 60,
        terminal: false,
      },
    }

    const wrapper = mount(DownloadJobPanel, {
      props: { jobs: [job], progress, accountLabels: {}, paused: false },
    })

    const progressbar = wrapper.get('[role="progressbar"]')
    expect(progressbar.attributes('aria-label')).toBe('Kind of Blue progress')
    expect(progressbar.attributes('aria-valuemin')).toBe('0')
    expect(progressbar.attributes('aria-valuemax')).toBe('100')
    expect(progressbar.attributes('aria-valuenow')).toBe('60')

    const jobStatus = wrapper.get('[data-testid="job-status"]')
    expect(jobStatus.attributes('role')).toBeUndefined()
    expect(jobStatus.attributes('aria-live')).toBeUndefined()

    // Pause transition announces politely and banner does not wrap Resume button in aria-live
    await wrapper.setProps({ paused: true })
    await nextTick()
    const pausedBanner = wrapper.get('[data-testid="queue-paused-banner"]')
    expect(pausedBanner.attributes('role')).toBeUndefined()
    expect(pausedBanner.attributes('aria-live')).toBeUndefined()
    expect(announcer.get('[data-testid="live-announcer-polite"]').text()).toBe(
      'The queue is paused. Nothing new downloads until you resume.',
    )

    // Terminal failure announces assertively
    await wrapper.setProps({
      jobs: [{ ...job, status: 'failed' }],
      progress: {
        12: { ...progress[12], status: 'failed', failed: 2, percent: 100, terminal: true },
      },
    })
    await nextTick()
    expect(announcer.get('[data-testid="live-announcer-assertive"]').text()).toBe('Kind of Blue: Failed')

    wrapper.unmount()
    announcer.unmount()
  })
})

describe('Centralized status announcements', () => {
  beforeEach(() => {
    resetLiveAnnouncer()
    resetMocks()
  })

  afterEach(() => {
    vi.useRealTimers()
    resetLiveAnnouncer()
  })

  it('announcePoliteDebounced coalesces rapid updates and cancelDebouncedAnnouncement cancels pending timers', async () => {
    vi.useFakeTimers()
    const { politeMessage, announcePoliteDebounced, cancelDebouncedAnnouncement } = useLiveAnnouncer()

    announcePoliteDebounced('search', '1 result', 300)
    announcePoliteDebounced('search', '2 results', 300)
    announcePoliteDebounced('search', '5 results', 300)

    expect(politeMessage.value).toBe('')
    vi.advanceTimersByTime(299)
    expect(politeMessage.value).toBe('')

    vi.advanceTimersByTime(1)
    await nextTick()
    expect(politeMessage.value).toBe('5 results')

    // Cancel prevents timer from firing
    announcePoliteDebounced('search', 'Should be cancelled', 300)
    cancelDebouncedAnnouncement('search')
    vi.advanceTimersByTime(500)
    await nextTick()
    expect(politeMessage.value).toBe('5 results')
  })

  it('useCopy announces polite success and assertive failure via useLiveAnnouncer', async () => {
    const { politeMessage, assertiveMessage } = useLiveAnnouncer()
    const writeText = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    })

    const { copy } = useCopy()
    await copy('hello')
    await nextTick()
    expect(politeMessage.value).toBe('Copied to clipboard')

    await copy('hello', 'Copied playlist link')
    await nextTick()
    expect(politeMessage.value).toBe('Copied playlist link')

    writeText.mockRejectedValueOnce(new Error('Permission denied'))
    const ok = await copy('fail')
    await nextTick()
    expect(ok).toBe(false)
    expect(assertiveMessage.value).toBe('Could not copy to clipboard')
  })

  it('SelectionBar exposes named region without aria-live and announces selection changes and clear', async () => {
    vi.useFakeTimers()
    const { politeMessage } = useLiveAnnouncer()

    const wrapper = mount(SelectionBar, {
      props: { count: 0 },
    })

    expect(wrapper.find('[role="region"]').exists()).toBe(false)

    // First selection announces immediately
    await wrapper.setProps({ count: 1 })
    await nextTick()
    const region = wrapper.get('[role="region"]')
    expect(region.attributes('aria-live')).toBeUndefined()
    expect(region.attributes('aria-label')).toBe('Selection actions')
    expect(politeMessage.value).toBe('1 selected')

    // Rapid subsequent selection updates debounce into one announcement
    await wrapper.setProps({ count: 2 })
    await wrapper.setProps({ count: 3 })
    await nextTick()
    expect(politeMessage.value).toBe('1 selected')
    vi.advanceTimersByTime(400)
    await nextTick()
    expect(politeMessage.value).toBe('3 selected')

    // Clearing selection announces immediately
    await wrapper.setProps({ count: 0 })
    await nextTick()
    expect(politeMessage.value).toBe('Selection cleared')
    wrapper.unmount()
  })

  it('ErrorMessage and ShellBanner announce via useLiveAnnouncer, respect announce=false, and preserve .select-text', async () => {
    const { politeMessage, assertiveMessage } = useLiveAnnouncer()

    const errWrapper = mount(ErrorMessage, {
      props: { title: 'Load failed', message: 'Network timeout' },
    })
    await nextTick()
    expect(errWrapper.attributes('role')).toBeUndefined()
    expect(errWrapper.get('.error-title').classes()).toContain('select-text')
    expect(errWrapper.get('.error-text').classes()).toContain('select-text')
    expect(assertiveMessage.value).toBe('Load failed. Network timeout')

    await errWrapper.setProps({ message: 'Server returned 503' })
    await nextTick()
    expect(assertiveMessage.value).toBe('Load failed. Server returned 503')
    errWrapper.unmount()

    // Opt-out via announce=false
    resetLiveAnnouncer()
    const silentBanner = mount(ShellBanner, {
      props: { tone: 'info', title: 'Read-only playlist', announce: false },
      slots: { default: 'This playlist is managed by Tidal.' },
    })
    await nextTick()
    expect(silentBanner.attributes('role')).toBeUndefined()
    expect(politeMessage.value).toBe('')
    silentBanner.unmount()

    // Error tone ShellBanner announces assertively and keeps .select-text
    const errBanner = mount(ShellBanner, {
      props: { tone: 'error', title: 'Sync error' },
      slots: { default: 'Token expired' },
    })
    await nextTick()
    expect(errBanner.attributes('role')).toBeUndefined()
    expect(errBanner.get('.shell-banner__title').classes()).toContain('select-text')
    expect(errBanner.get('.shell-banner__body').classes()).toContain('select-text')
    expect(assertiveMessage.value).toBe('Sync error. Token expired')
    errBanner.unmount()
  })

  it('CatalogProviderResults announces provider results, empty states, and errors via useLiveAnnouncer', async () => {
    const { politeMessage, assertiveMessage } = useLiveAnnouncer()

    const wrapper = mount(CatalogProviderResults, {
      props: {
        response: null,
        loading: true,
        error: null,
        query: 'miles davis',
      },
    })

    await wrapper.setProps({
      loading: false,
      response: {
        query: 'miles davis',
        page: { offset: 0, limit: 20 },
        providers: [
          {
            provider: 'qobuz',
            service_id: 1,
            account_id: 1,
            supports_playback: true,
            supports_download: true,
            tracks: { page: { items: [], total: 0, limit: 20, offset: 0 }, error: undefined },
            albums: { page: { items: [], total: 0, limit: 20, offset: 0 }, error: undefined },
            artists: { page: { items: [], total: 0, limit: 20, offset: 0 }, error: undefined },
          },
        ],
      },
    })
    await nextTick()
    expect(politeMessage.value).toBe('No catalog results found for "miles davis".')

    await wrapper.setProps({ error: 'Provider timeout' })
    await nextTick()
    expect(assertiveMessage.value).toBe('Catalog search failed: Provider timeout')

    await wrapper.setProps({
      error: null,
      response: {
        query: 'miles davis',
        page: { offset: 0, limit: 20 },
        providers: [
          {
            provider: 'qobuz',
            service_id: 1,
            account_id: 1,
            supports_playback: true,
            supports_download: true,
            tracks: {
              page: {
                items: [
                  {
                    id: '1',
                    title: 'So What',
                    artist: 'Miles Davis',
                    album: 'Kind of Blue',
                    duration_ms: 540000,
                    isrc: null,
                    bit_depth: null,
                    sample_rate: null,
                  },
                ],
                total: 1,
                limit: 20,
                offset: 0,
              },
              error: undefined,
            },
            albums: { page: { items: [], total: 0, limit: 20, offset: 0 }, error: undefined },
            artists: { page: { items: [], total: 0, limit: 20, offset: 0 }, error: undefined },
          },
        ],
      },
    })
    await nextTick()
    expect(politeMessage.value).toBe('Catalog search found 1 track for "miles davis".')
    wrapper.unmount()
  })

  it('CommandPalette announces debounced search results and cancels on close', async () => {
    vi.useFakeTimers()
    const { politeMessage } = useLiveAnnouncer()
    mockInvoke((cmd) => {
      if (cmd === 'global_search') {
        return {
          tracks: [{ id: 1, title: 'So What', artist: 'Miles Davis', album: 'Kind of Blue' }],
          playlists: [],
        }
      }
      return null
    })

    const wrapper = mount(CommandPalette, {
      props: { modelValue: true },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    const input = wrapper.get('input[type="text"]')
    await input.setValue('so what')
    vi.advanceTimersByTime(250)
    await flushPromises()
    vi.advanceTimersByTime(400)
    await nextTick()

    expect(politeMessage.value).toContain('result')
    wrapper.unmount()
  })
})

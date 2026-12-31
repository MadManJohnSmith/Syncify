import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { defineComponent, h, nextTick } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import { createMemoryHistory, createRouter, type RouteRecordRaw } from 'vue-router'
import App from '@/App.vue'
import AppHeader from '@/components/shell/AppHeader.vue'
import AppSidebar from '@/components/shell/AppSidebar.vue'
import StatusBar from '@/components/StatusBar.vue'
import ViewErrorBoundary from '@/components/shell/ViewErrorBoundary.vue'
import {
  installGlobalErrorHandlers,
  resetRuntimeErrorCaptureForTests,
} from '@/utils/runtimeErrorCapture'
import { flushPendingLogs, resetLogs, useLogs } from '@/composables/useLogs'
import { useToast } from '@/composables/useToast'
import { resetMocks } from '../setup'

function clearToasts(): void {
  const toast = useToast()
  for (const item of [...toast.toasts.value]) {
    toast.dismiss(item.id)
  }
  toast.clearAllHistory()
}

describe('ViewErrorBoundary and global runtime error capture', () => {
  let consoleErrorSpy: ReturnType<typeof vi.spyOn>
  let consoleWarnSpy: ReturnType<typeof vi.spyOn>

  beforeEach(() => {
    resetMocks()
    resetLogs()
    clearToasts()
    resetRuntimeErrorCaptureForTests()
    consoleErrorSpy = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    consoleWarnSpy = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
  })

  afterEach(() => {
    consoleErrorSpy.mockRestore()
    consoleWarnSpy.mockRestore()
    resetRuntimeErrorCaptureForTests()
    clearToasts()
    resetLogs()
  })

  it('catches setup() errors in a child view while keeping AppHeader, AppSidebar, and StatusBar mounted', async () => {
    let shouldThrow = true
    const BrokenSetupLibrary = defineComponent({
      name: 'LibraryView',
      setup() {
        if (shouldThrow) {
          throw new Error('Catalog index failed during setup')
        }
        return () => h('div', { 'data-testid': 'recovered-library' }, 'Library recovered')
      },
    })
    const HealthyDashboard = defineComponent({
      name: 'DashboardView',
      setup() {
        return () => h('div', { 'data-testid': 'healthy-dashboard' }, 'Dashboard ready')
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', redirect: '/dashboard' },
        { path: '/dashboard', name: 'Dashboard', component: HealthyDashboard },
        { path: '/library', name: 'Library', component: BrokenSetupLibrary },
      ],
    })
    await router.push('/library')
    await router.isReady()

    const wrapper = mount(App, { global: { plugins: [router] } })
    await flushPromises()
    await nextTick()

    const alert = wrapper.find('#page-content [data-testid="view-error-boundary"]')
    expect(alert.exists()).toBe(true)
    expect(alert.text()).toContain('This view ran into a problem')
    expect(alert.text()).toContain('Library could not finish rendering')
    expect(wrapper.find('[data-testid="live-announcer-assertive"]').text()).toContain('This view ran into a problem')

    // Outer desktop shell stays mounted and interactive
    expect(wrapper.findComponent(AppHeader).exists()).toBe(true)
    expect(wrapper.findComponent(AppSidebar).exists()).toBe(true)
    expect(wrapper.findComponent(StatusBar).exists()).toBe(true)

    // Expandable technical details remain collapsed by default and show diagnostics on click
    expect(wrapper.find('.error-detail').exists()).toBe(false)
    const showDetailsBtn = alert.findAll('button').find((b) => b.text() === 'Show details')
    expect(showDetailsBtn).toBeDefined()
    await showDetailsBtn!.trigger('click')
    const detailText = wrapper.find('.error-detail').text()
    expect(detailText).toContain('Route: /library')
    expect(detailText).toContain('Catalog index failed during setup')

    // Clicking Reload view recovers once the error condition clears
    shouldThrow = false
    await wrapper.find('[data-testid="view-error-reload"]').trigger('click')
    await flushPromises()
    await nextTick()

    expect(wrapper.find('#page-content [data-testid="view-error-boundary"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="recovered-library"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('catches render() errors in a child view and recovers on Reload view', async () => {
    let shouldThrow = true
    const BrokenRenderDownloads = defineComponent({
      name: 'DownloadsView',
      render() {
        if (shouldThrow) {
          throw new Error('Render crash in downloads queue')
        }
        return h('div', { 'data-testid': 'recovered-downloads' }, 'Downloads ok')
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', redirect: '/downloads' },
        { path: '/dashboard', name: 'Dashboard', component: { template: '<div />' } },
        { path: '/downloads', name: 'Downloads', component: BrokenRenderDownloads },
      ],
    })
    await router.push('/downloads')
    await router.isReady()

    const wrapper = mount(App, { global: { plugins: [router] } })
    await flushPromises()
    await nextTick()

    const alert = wrapper.find('#page-content [data-testid="view-error-boundary"]')
    expect(alert.exists()).toBe(true)
    expect(alert.text()).toContain('Downloads could not finish rendering')
    expect(wrapper.find('[data-testid="live-announcer-assertive"]').text()).toContain('Downloads could not finish rendering')

    shouldThrow = false
    await wrapper.find('[data-testid="view-error-reload"]').trigger('click')
    await flushPromises()
    await nextTick()

    expect(wrapper.find('#page-content [data-testid="view-error-boundary"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="recovered-downloads"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('preserves healthy KeepAlive hubs when another hub crashes and increments only the failed route reset key', async () => {
    let dashboardMounts = 0
    let libraryMounts = 0
    let libraryShouldCrash = true

    const DashboardHub = defineComponent({
      name: 'DashboardView',
      setup() {
        dashboardMounts++
        return () => h('div', { 'data-testid': 'dashboard-hub' }, `Dashboard mounts: ${dashboardMounts}`)
      },
    })

    const LibraryHub = defineComponent({
      name: 'LibraryView',
      setup() {
        libraryMounts++
        if (libraryShouldCrash) {
          throw new Error('Library hub crashed')
        }
        return () => h('div', { 'data-testid': 'library-hub' }, `Library mounts: ${libraryMounts}`)
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', redirect: '/dashboard' },
        { path: '/dashboard', name: 'Dashboard', component: DashboardHub },
        { path: '/library', name: 'Library', component: LibraryHub },
      ],
    })

    await router.push('/dashboard')
    await router.isReady()

    const wrapper = mount(App, { global: { plugins: [router] } })
    await flushPromises()
    await nextTick()

    expect(dashboardMounts).toBe(1)
    expect(wrapper.find('[data-testid="dashboard-hub"]').exists()).toBe(true)

    // Navigate to Library which crashes
    await router.push('/library')
    await flushPromises()
    await nextTick()

    expect(libraryMounts).toBe(1)
    expect(wrapper.find('[data-testid="view-error-boundary"]').exists()).toBe(true)

    const boundaryVm = wrapper.findComponent(ViewErrorBoundary).vm as unknown as {
      routeResetVersions: Record<string, number>
    }
    expect(boundaryVm.routeResetVersions.Library).toBe(1)
    expect(boundaryVm.routeResetVersions.Dashboard).toBeUndefined()

    // Navigate back to Dashboard via Go to Dashboard: fallback clears AND Dashboard is reused from KeepAlive
    await wrapper.find('[data-testid="view-error-secondary"]').trigger('click')
    await flushPromises()
    await nextTick()

    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect(wrapper.find('[data-testid="view-error-boundary"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="dashboard-hub"]').exists()).toBe(true)
    expect(dashboardMounts).toBe(1)

    // Returning to Library mounts a fresh instance with the bumped reset key
    libraryShouldCrash = false
    await router.push('/library')
    await flushPromises()
    await nextTick()

    expect(wrapper.find('[data-testid="library-hub"]').exists()).toBe(true)
    expect(libraryMounts).toBe(2)
    expect(dashboardMounts).toBe(1)
    wrapper.unmount()
  })

  it('offers Reload app instead of Go to Dashboard when already on /dashboard', async () => {
    const CrashingDashboard = defineComponent({
      name: 'DashboardView',
      setup() {
        throw new Error('Dashboard startup render error')
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', redirect: '/dashboard' },
        { path: '/dashboard', name: 'Dashboard', component: CrashingDashboard },
      ],
    })
    await router.push('/dashboard')
    await router.isReady()

    const wrapper = mount(App, { global: { plugins: [router] } })
    await flushPromises()
    await nextTick()

    const secondaryBtn = wrapper.find('[data-testid="view-error-secondary"]')
    expect(secondaryBtn.exists()).toBe(true)
    expect(secondaryBtn.text()).toBe('Reload app')
    wrapper.unmount()
  })

  it('displays route-load fallback on dynamic import failure via router.onError and retries navigation on click', async () => {
    let chunkAttempts = 0
    const SettingsLoaded = defineComponent({
      name: 'SettingsView',
      setup() {
        return () => h('div', { 'data-testid': 'settings-loaded' }, 'Settings ready')
      },
    })
    const DashboardOk = defineComponent({
      name: 'DashboardView',
      setup() {
        return () => h('div', { 'data-testid': 'dashboard-ok' }, 'Dashboard ready')
      },
    })

    const routes: RouteRecordRaw[] = [
      { path: '/', redirect: '/dashboard' },
      { path: '/dashboard', name: 'Dashboard', component: DashboardOk },
      {
        path: '/settings',
        name: 'Settings',
        component: () => {
          chunkAttempts++
          if (chunkAttempts === 1) {
            return Promise.reject(
              new TypeError('Failed to fetch dynamically imported module: /assets/SettingsView.js'),
            )
          }
          return Promise.resolve(SettingsLoaded)
        },
      },
    ]

    const router = createRouter({ history: createMemoryHistory(), routes })
    await router.push('/dashboard')
    await router.isReady()

    const cleanups: Array<() => void> = []
    const wrapper = mount(App, {
      global: {
        plugins: [
          router,
          {
            install(app) {
              cleanups.push(installGlobalErrorHandlers(app, router))
            },
          },
        ],
      },
    })
    await flushPromises()

    // Trigger dynamic import failure
    await router.push('/settings').catch(() => undefined)
    await flushPromises()
    await nextTick()

    const alert = wrapper.find('#page-content [data-testid="view-error-boundary"]')
    expect(alert.exists()).toBe(true)
    expect(alert.text()).toContain('Could not load this view')
    expect(alert.text()).toContain('Settings could not be loaded')
    expect(wrapper.find('[data-testid="live-announcer-assertive"]').text()).toContain('Could not load this view')
    expect(wrapper.find('[data-testid="view-error-reload"]').text()).toContain('Retry')

    // Click Retry -> re-runs the failed route navigation and mounts Settings
    await wrapper.find('[data-testid="view-error-reload"]').trigger('click')
    await flushPromises()
    await nextTick()

    expect(chunkAttempts).toBe(2)
    expect(router.currentRoute.value.path).toBe('/settings')
    expect(wrapper.find('#page-content [data-testid="view-error-boundary"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="settings-loaded"]').exists()).toBe(true)

    cleanups.forEach((fn) => fn())
    wrapper.unmount()
  })

  it('logs unhandledrejection and shows a non-blocking toast linking to /logs without replacing the active view', async () => {
    const HealthyView = defineComponent({
      name: 'LibraryView',
      setup() {
        return () => h('div', { 'data-testid': 'active-library-view' }, 'Library stays intact')
      },
    })
    const LogsStub = defineComponent({
      name: 'LogsView',
      setup() {
        return () => h('div', { 'data-testid': 'logs-view' }, 'Logs')
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', redirect: '/library' },
        { path: '/library', name: 'Library', component: HealthyView },
        { path: '/logs', name: 'Logs', component: LogsStub },
      ],
    })
    await router.push('/library')
    await router.isReady()

    const cleanups: Array<() => void> = []
    const wrapper = mount(App, {
      global: {
        plugins: [
          router,
          {
            install(app) {
              cleanups.push(installGlobalErrorHandlers(app, router))
            },
          },
        ],
      },
    })
    await flushPromises()

    const rejectionReason = new Error('Background IPC timeout')
    const rejectionEvent = new Event('unhandledrejection') as PromiseRejectionEvent
    Object.defineProperty(rejectionEvent, 'reason', { value: rejectionReason })
    window.dispatchEvent(rejectionEvent)
    flushPendingLogs()
    await flushPromises()
    await nextTick()

    // Active view is NOT replaced by crash screen
    expect(wrapper.find('[data-testid="view-error-boundary"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="active-library-view"]').exists()).toBe(true)

    // Structured error logged to useLogs
    const { logs } = useLogs()
    expect(logs.value.some((l) => l.level === 'error' && l.message.includes('Background IPC timeout'))).toBe(true)

    // Non-blocking error toast with link to /logs
    const toast = useToast()
    const errorToast = toast.toasts.value.find(
      (t) => t.type === 'error' && t.description?.includes('Background IPC timeout'),
    )
    expect(errorToast).toBeDefined()
    expect(errorToast?.actions?.[0]?.route).toBe('/logs')

    // Clicking the toast action navigates to /logs
    await errorToast!.actions![0].handler()
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/logs')

    cleanups.forEach((fn) => fn())
    wrapper.unmount()
  })

  it('keeps the view mounted and shows a toast when an event handler fails', async () => {
    const HealthyLibrary = defineComponent({
      name: 'LibraryView',
      setup() {
        const fail = () => { throw new Error('Row action failed') }
        return () => h('button', { 'data-testid': 'failing-action', onClick: fail }, 'Go')
      },
    })
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [{ path: '/', redirect: '/library' }, { path: '/library', name: 'Library', component: HealthyLibrary }],
    })
    await router.push('/library')
    await router.isReady()

    const cleanups: Array<() => void> = []
    const wrapper = mount(App, {
      global: { plugins: [router, { install(app) { cleanups.push(installGlobalErrorHandlers(app, router)) } }] },
    })
    await flushPromises()

    await wrapper.get('[data-testid="failing-action"]').trigger('click')
    await flushPromises()

    expect(useToast().toasts.value.some((t) => t.description?.includes('Row action failed'))).toBe(true)
    expect(wrapper.find('[data-testid="view-error-boundary"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="failing-action"]').exists()).toBe(true)
    cleanups.forEach((fn) => fn())
    wrapper.unmount()
  })

  // Production builds of Vue replace the description with an error code.
  it.each([
    { label: 'render function', code: 1, fallback: true },
    { label: 'watcher callback', code: 3, fallback: false },
    { label: 'native event handler', code: 5, fallback: false },
  ])('classifies the production error code of a $label', async ({ code, fallback }) => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [{ path: '/library', name: 'Library', component: { template: '<div />' } }],
    })
    await router.push('/library')
    await router.isReady()
    const wrapper = mount(ViewErrorBoundary, { global: { plugins: [router] } })
    const { ec: capturedHooks } = wrapper.vm.$ as unknown as {
      ec: Array<(err: unknown, instance: unknown, info: string) => unknown>
    }
    capturedHooks.forEach((hook) =>
      hook(new Error(`minified ${code}`), null, `https://vuejs.org/error-reference/#runtime-${code}`))
    await nextTick()
    expect(wrapper.find('[data-testid="view-error-boundary"]').exists()).toBe(fallback)
    wrapper.unmount()
  })

  it('deduplicates errors caught by ViewErrorBoundary so app.config.errorHandler does not emit duplicate toasts', async () => {
    const sharedError = new Error('Duplicate render explosion')
    const CrashingChild = defineComponent({
      name: 'LibraryView',
      setup() {
        throw sharedError
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', redirect: '/library' },
        { path: '/library', name: 'Library', component: CrashingChild },
      ],
    })
    await router.push('/library')
    await router.isReady()

    const cleanups: Array<() => void> = []
    let installedErrorHandler: ((err: unknown, instance: unknown, info: string) => void) | undefined
    const wrapper = mount(App, {
      global: {
        plugins: [
          router,
          {
            install(app) {
              cleanups.push(installGlobalErrorHandlers(app, router))
              installedErrorHandler = app.config.errorHandler as typeof installedErrorHandler
            },
          },
        ],
      },
    })
    await flushPromises()
    await nextTick()

    expect(wrapper.find('[data-testid="view-error-boundary"]').exists()).toBe(true)
    const toast = useToast()
    const toastsBefore = toast.toasts.value.length

    // Even if the same error object reaches app.config.errorHandler, it is deduplicated
    installedErrorHandler?.(sharedError, null, 'render')
    await flushPromises()

    expect(toast.toasts.value.length).toBe(toastsBefore)

    cleanups.forEach((fn) => fn())
    wrapper.unmount()
  })
})

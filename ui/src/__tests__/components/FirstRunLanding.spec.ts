/**
 * First-run landing: zero accounts on a fresh install lands directly on
 * /dashboard with no blocking OnboardingWizard modal, initializes the OS
 * default download folder when no download path is saved, and preserves the
 * retry toast when the account list cannot be read.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import App from '@/App.vue'
import { useToast } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'

function stubBackend(accounts: unknown[], downloadSettings: Record<string, unknown> = { library_root: '/music/library', staging_root: '/music/library/.staging' }) {
  const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
  mockInvoke((cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args })
    if (cmd === 'run_health_check') {
      return {
        database_ok: true,
        python_ok: true,
        ffmpeg_available: true,
        chromaprint_available: true,
        services_configured: ['qobuz'],
        errors: [],
      }
    }
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_download_settings') return downloadSettings
    if (cmd === 'get_default_download_path') return '/Users/test/Music/Syncify'
    return []
  })
  return calls
}

/** Minimal in-memory router: the shell only needs to land somewhere real. */
function testRouter() {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', redirect: '/dashboard' },
      { path: '/dashboard', name: 'dashboard', component: { template: '<div />' } },
      { path: '/accounts', name: 'accounts', component: { template: '<div />' } },
    ],
  })
}

function mountApp(router: ReturnType<typeof testRouter>) {
  return mount(App, {
    global: {
      plugins: [router],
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
}

beforeEach(() => {
  resetMocks()
  localStorage.clear()
})

async function mountAt(accounts: unknown[], downloadSettings?: Record<string, unknown>) {
  const calls = stubBackend(accounts, downloadSettings)
  const router = testRouter()
  router.push('/')
  await router.isReady()
  const wrapper = mountApp(router)
  await flushPromises()
  return { wrapper, router, calls }
}

describe('first-run landing (inline Dashboard setup)', () => {
  it('lands directly on /dashboard with zero accounts and no fullscreen onboarding modal', async () => {
    const { wrapper, router } = await mountAt([])

    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect(wrapper.find('.onboarding-wizard').exists()).toBe(false)
    expect(wrapper.findComponent({ name: 'OnboardingWizard' }).exists()).toBe(false)
    expect(wrapper.findAll('[data-tour]')).toHaveLength(0)
    wrapper.unmount()
  })

  it('stays on /dashboard when there are accounts', async () => {
    const { wrapper, router } = await mountAt([{ id: 1, service_id: 1, is_active: true }])

    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect(wrapper.findComponent({ name: 'OnboardingWizard' }).exists()).toBe(false)
    wrapper.unmount()
  })

  it('initializes the OS default download folder when no download path is saved', async () => {
    const { wrapper, calls } = await mountAt([], { library_root: '', download_path: '' })

    const saveCall = calls.find(c => c.cmd === 'save_settings_batch')
    expect(saveCall).toBeDefined()
    expect(saveCall?.args?.settings).toEqual({
      dl_download_path: '/Users/test/Music/Syncify',
      download_dir: '/Users/test/Music/Syncify',
    })
    wrapper.unmount()
  })

  it('does not overwrite an already-saved download path on startup', async () => {
    const { wrapper, calls } = await mountAt([], { library_root: '/custom/music' })

    expect(calls.some(c => c.cmd === 'save_settings_batch')).toBe(false)
    wrapper.unmount()
  })

  it('S-75: a failing settings read does not discard the account read or overwrite settings', async () => {
    const calls: string[] = []
    mockInvoke((cmd: string) => {
      calls.push(cmd)
      if (cmd === 'run_health_check') return { database_ok: true, errors: [] }
      if (cmd === 'get_download_settings') throw new Error('settings locked')
      return []
    })
    const router = testRouter()
    router.push('/')
    await router.isReady()
    const wrapper = mountApp(router)
    await flushPromises()

    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect(calls).toContain('get_accounts')
    expect(calls).not.toContain('save_settings_batch')
    wrapper.unmount()
  })

  it('S-75: retries a transient account read before deciding', async () => {
    vi.useFakeTimers()
    let reads = 0
    mockInvoke((cmd: string) => {
      if (cmd === 'run_health_check') return { database_ok: true, errors: [] }
      if (cmd === 'get_accounts') {
        reads += 1
        if (reads === 1) throw new Error('database is locked')
      }
      return []
    })
    const router = testRouter()
    router.push('/')
    await router.isReady()
    const wrapper = mountApp(router)
    await vi.advanceTimersByTimeAsync(1_000)
    await flushPromises()

    expect(reads).toBe(2)
    expect(router.currentRoute.value.path).toBe('/dashboard')
    wrapper.unmount()
    vi.useRealTimers()
  })

  it('S-75: an unreadable account list says so and offers a retry instead of guessing', async () => {
    vi.useFakeTimers()
    let readable = false
    let attempts = 0
    mockInvoke((cmd: string) => {
      if (cmd === 'run_health_check') return { database_ok: true, errors: [] }
      if (cmd === 'get_accounts') {
        attempts += 1
        if (!readable) throw new Error('backend unavailable')
      }
      return []
    })
    const router = testRouter()
    router.push('/')
    await router.isReady()
    const wrapper = mountApp(router)
    await vi.advanceTimersByTimeAsync(1_000)
    await flushPromises()

    expect(router.currentRoute.value.path).toBe('/dashboard')
    const notice = useToast().toasts.value.find(t => t.type === 'error' && t.actions?.length)
    expect(notice).toBeDefined()

    readable = true
    const beforeRetry = attempts
    await notice!.actions![0].handler()
    await flushPromises()
    expect(attempts).toBeGreaterThan(beforeRetry)
    expect(router.currentRoute.value.path).toBe('/dashboard')
    wrapper.unmount()
    vi.useRealTimers()
  })
})

describe('narrow-window drawer (X-73)', () => {
  it('closes on a tap on the backdrop', async () => {
    const original = window.matchMedia
    window.matchMedia = (() => ({ matches: true })) as unknown as typeof window.matchMedia
    try {
      const { wrapper } = await mountAt([{ id: 1, service_id: 1, is_active: true }])
      expect(document.querySelector('[data-testid="nav-backdrop"]')).toBeNull()

      wrapper.findComponent({ name: 'AppHeader' }).vm.$emit('toggle-nav')
      await flushPromises()
      const backdrop = document.querySelector<HTMLElement>('[data-testid="nav-backdrop"]')
      expect(backdrop).not.toBeNull()
      backdrop!.click()
      await flushPromises()

      expect(document.querySelector('[data-testid="nav-drawer"]')).toBeNull()
      wrapper.unmount()
    } finally {
      window.matchMedia = original
    }
  })
})

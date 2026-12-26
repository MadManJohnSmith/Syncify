/**
 * First-run landing (issue #93, ADR-0007 decision 15, amended 2026-12-21).
 *
 * Zero accounts on a fresh install opens the welcome wizard; once it was
 * finished or skipped, the shell lands on /accounts (the empty state). With
 * accounts on file nothing changes, and an unreadable count is retried, then reported.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import App from '@/App.vue'
import { useToast } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'

function stubBackend(accounts: unknown[]) {
  mockInvoke((cmd: string) => {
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
    if (cmd === 'get_download_settings') {
      return { library_root: '/music/library', staging_root: '/music/library/.staging' }
    }
    return []
  })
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
        OnboardingWizard: true,
      },
    },
  })
}

beforeEach(() => {
  resetMocks()
  localStorage.clear()
})

type Vm = { showOnboarding: boolean }

async function mountAt(accounts: unknown[]) {
  stubBackend(accounts)
  const router = testRouter()
  router.push('/')
  await router.isReady()
  const wrapper = mountApp(router)
  await flushPromises()
  return { wrapper, router, vm: wrapper.vm as unknown as Vm }
}

describe('first-run landing (#93)', () => {
  it('opens the wizard on a first launch with zero accounts, and lands on /accounts when it closes', async () => {
    const { wrapper, router, vm } = await mountAt([])

    expect(vm.showOnboarding).toBe(true)
    const wizard = wrapper.findComponent({ name: 'OnboardingWizard' })
    expect(wizard.exists()).toBe(true)

    wizard.vm.$emit('skip')
    await flushPromises()

    expect(vm.showOnboarding).toBe(false)
    expect(router.currentRoute.value.path).toBe('/accounts')
    expect(localStorage.getItem('syncify_onboarding_completed')).toBe('true')
    wrapper.unmount()
  })

  it('does not open the wizard when there are accounts', async () => {
    const { wrapper, router, vm } = await mountAt([{ id: 1, service_id: 1, is_active: true }])

    expect(vm.showOnboarding).toBe(false)
    expect(router.currentRoute.value.path).toBe('/dashboard')
    wrapper.unmount()
  })

  it.each(['syncify_onboarding_completed', 'syncify_onboarding_complete'])(
    'goes to /accounts without the wizard when %s says it was already done',
    async (key) => {
      localStorage.setItem(key, 'true')
      const { wrapper, router, vm } = await mountAt([])

      expect(vm.showOnboarding).toBe(false)
      expect(router.currentRoute.value.path).toBe('/accounts')
      wrapper.unmount()
    },
  )

  it('S-75: reopens a wizard that was started and never finished, even with accounts on file', async () => {
    localStorage.setItem('syncify_onboarding_started', 'true')
    const { wrapper, vm } = await mountAt([{ id: 1, service_id: 1, is_active: true }])

    expect(vm.showOnboarding).toBe(true)
    wrapper.findComponent({ name: 'OnboardingWizard' }).vm.$emit('complete')
    await flushPromises()
    expect(localStorage.getItem('syncify_onboarding_started')).toBeNull()
    wrapper.unmount()
  })

  it('S-75: marks the setup as started when the wizard opens', async () => {
    const { wrapper } = await mountAt([])
    expect(localStorage.getItem('syncify_onboarding_started')).toBe('true')
    wrapper.unmount()
  })

  it('S-75: a failing settings read does not discard the account read', async () => {
    mockInvoke((cmd: string) => {
      if (cmd === 'run_health_check') return { database_ok: true, errors: [] }
      if (cmd === 'get_download_settings') throw new Error('settings locked')
      return []
    })
    const router = testRouter()
    router.push('/')
    await router.isReady()
    const wrapper = mountApp(router)
    await flushPromises()

    expect((wrapper.vm as unknown as Vm).showOnboarding).toBe(true)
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

    expect((wrapper.vm as unknown as Vm).showOnboarding).toBe(true)
    wrapper.unmount()
    vi.useRealTimers()
  })

  it('S-75: an unreadable account list says so and offers a retry instead of guessing', async () => {
    vi.useFakeTimers()
    let readable = false
    mockInvoke((cmd: string) => {
      if (cmd === 'run_health_check') return { database_ok: true, errors: [] }
      if (cmd === 'get_accounts' && !readable) throw new Error('backend unavailable')
      return []
    })
    const router = testRouter()
    router.push('/')
    await router.isReady()
    const wrapper = mountApp(router)
    await vi.advanceTimersByTimeAsync(1_000)
    await flushPromises()

    const vm = wrapper.vm as unknown as Vm
    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect(vm.showOnboarding).toBe(false)
    const notice = useToast().toasts.value.find(t => t.type === 'error' && t.actions?.length)
    expect(notice).toBeDefined()

    readable = true
    await notice!.actions![0].handler()
    await flushPromises()
    expect(vm.showOnboarding).toBe(true)
    wrapper.unmount()
    vi.useRealTimers()
  })
})

describe('narrow-window drawer (X-73)', () => {
  it('closes on a tap on the backdrop', async () => {
    const original = window.matchMedia
    window.matchMedia = (() => ({ matches: true })) as unknown as typeof window.matchMedia
    try {
      localStorage.setItem('syncify_onboarding_completed', 'true')
      const { wrapper } = await mountAt([{ id: 1, service_id: 1, is_active: true }])
      expect(wrapper.find('[data-testid="nav-backdrop"]').exists()).toBe(false)

      wrapper.findComponent({ name: 'AppHeader' }).vm.$emit('toggle-nav')
      await flushPromises()
      await wrapper.get('[data-testid="nav-backdrop"]').trigger('click')

      expect(wrapper.find('[data-testid="nav-drawer"]').exists()).toBe(false)
      wrapper.unmount()
    } finally {
      window.matchMedia = original
    }
  })
})

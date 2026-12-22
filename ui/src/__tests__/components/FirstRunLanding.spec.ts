/**
 * First-run landing (issue #93, ADR-0007 decision 15, amended 2026-12-21).
 *
 * Zero accounts on a fresh install opens the welcome wizard; once it was
 * finished or skipped, the shell lands on /accounts (the empty state). With
 * accounts on file nothing changes, and an unreadable count means "unknown".
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import App from '@/App.vue'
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

  it('neither opens the wizard nor navigates when the account count cannot be read', async () => {
    mockInvoke((cmd: string) => {
      if (cmd === 'run_health_check') return { database_ok: true, errors: [] }
      if (cmd === 'get_accounts') throw new Error('backend unavailable')
      return []
    })
    const router = testRouter()
    router.push('/')
    await router.isReady()
    const wrapper = mountApp(router)
    await flushPromises()

    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect((wrapper.vm as unknown as Vm).showOnboarding).toBe(false)
    wrapper.unmount()
  })
})

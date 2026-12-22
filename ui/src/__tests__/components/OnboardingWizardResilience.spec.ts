/**
 * OnboardingWizardResilience.spec.ts
 * Tests for TASK-62: Elimination of mocks & false completion in OnboardingWizard.vue and App.vue.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import OnboardingWizard from '@/components/OnboardingWizard.vue'
import App from '@/App.vue'
import { resetMocks, mockInvoke } from '../setup'

describe('OnboardingWizard Resilience & Determinism (TASK-62)', () => {
  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    vi.restoreAllMocks()
  })

  afterEach(() => {
    localStorage.clear()
    vi.restoreAllMocks()
  })

  describe('testConnection determinism and elimination of Math.random', () => {

    it('determines connection from the accounts on file', async () => {
      const randomSpy = vi.spyOn(Math, 'random')

      mockInvoke((cmd, args) => {
        if (cmd === 'get_auth_status') {
          return { success: false, data: null, error: 'Not authenticated' }
        }
        if (cmd === 'get_services') {
          return [{ id: 1, name: 'spotify', display_name: 'Spotify' }]
        }
        if (cmd === 'get_accounts') {
          return [
            {
              id: 10,
              service_id: 1,
              display_name: 'TestUser',
              is_active: true,
              auth_status: 'connected',
            },
          ]
        }
        return null
      })

      const wrapper = mount(OnboardingWizard)
      await flushPromises()

      const vm = wrapper.vm as any
      const result = await vm.testConnection('spotify')

      expect(result).toBe(true)
      expect(randomSpy).not.toHaveBeenCalled()

      const spotify = vm.services.find((s: any) => s.id === 'spotify')
      expect(spotify.connected).toBe(true)
    })

    it('does not report a connection just because the status bridge answers success', async () => {
      // The real bridge answers success:true with connected:false when nobody is signed in.
      mockInvoke((cmd) => {
        if (cmd === 'get_auth_status') return { success: true, data: { connected: false }, error: null }
        if (cmd === 'get_services') return [{ id: 1, name: 'tidal', display_name: 'Tidal' }]
        if (cmd === 'get_accounts') return []
        return null
      })

      const wrapper = mount(OnboardingWizard)
      await flushPromises()
      const vm = wrapper.vm as any

      expect(await vm.testConnection('tidal')).toBe(false)
      expect(vm.services.find((s: any) => s.id === 'tidal').connected).toBe(false)
    })

    it('connects through the in-app login and waits for its outcome', async () => {
      const calls: string[] = []
      mockInvoke((cmd) => {
        calls.push(cmd)
        if (cmd === 'get_accounts' || cmd === 'get_services') return []
        if (cmd === 'start_account_login') return { service: 'qobuz', profile_key: 'p1' }
        if (cmd === 'account_login_active') return false
        if (cmd === 'account_login_outcome') return { outcome: 'completed', payload: { profile_key: 'p1' } }
        return null
      })

      const wrapper = mount(OnboardingWizard)
      await flushPromises()
      const vm = wrapper.vm as any
      const qobuz = vm.services.find((s: any) => s.id === 'qobuz')
      await vm.connectService(qobuz)

      expect(calls).toContain('start_account_login')
      expect(calls).not.toContain('start_auth_and_save')
      expect(qobuz.connected).toBe(true)
    })

    it('Escape cancels a pending login first, then skips the setup', async () => {
      const calls: string[] = []
      mockInvoke((cmd) => {
        calls.push(cmd)
        if (cmd === 'get_accounts' || cmd === 'get_services') return []
        if (cmd === 'start_account_login') return { service: 'qobuz', profile_key: 'p1' }
        if (cmd === 'account_login_active') return true
        if (cmd === 'cancel_account_login') return { cancelled: true, profile_key: 'p1' }
        return null
      })
      const wrapper = mount(OnboardingWizard)
      await flushPromises()
      const vm = wrapper.vm as any
      const qobuz = vm.services.find((s: any) => s.id === 'qobuz')
      const connecting = vm.connectService(qobuz)
      await flushPromises()

      const escape = () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
      escape()
      await connecting
      expect(calls).toContain('cancel_account_login')
      expect(qobuz.connected).toBe(false)
      expect(wrapper.emitted('skip')).toBeFalsy()

      escape()
      expect(wrapper.emitted('skip')).toBeTruthy()
      wrapper.unmount()
    })
  })

  describe('Events and Persistence in App.vue', () => {

    it.each(['skip', 'complete'])(
      'App.vue saves completion state in localStorage when OnboardingWizard emits @%s',
      async (event) => {
        mockInvoke((cmd) => {
          if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
          if (cmd === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
          return []
        })

        const wrapper = mount(App, {
          global: {
            stubs: {
              RouterView: true,
              RouterLink: true,
              OnboardingWizard: {
                name: 'OnboardingWizard',
                template: `<div class="stubbed-onboarding"><button class="btn-${event}" @click="$emit('${event}')">${event}</button></div>`,
                emits: ['complete', 'skip'],
              },
            },
          },
        })
        await flushPromises()

        // Force showOnboarding to true for testing handler
        const vm = wrapper.vm as any
        vm.showOnboarding = true
        await wrapper.vm.$nextTick()

        const button = wrapper.find(`.btn-${event}`)
        expect(button.exists()).toBe(true)

        await button.trigger('click')
        await flushPromises()

        expect(localStorage.getItem('syncify_onboarding_completed')).toBe('true')
        expect(vm.showOnboarding).toBe(false)
      },
    )
  })
})

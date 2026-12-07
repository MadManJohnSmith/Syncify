/**
 * OnboardingWizardResilience.spec.ts
 * Tests for TASK-62: Elimination of mocks & false completion in OnboardingWizard.vue and App.vue.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import OnboardingWizard from '@/components/OnboardingWizard.vue'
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
    it('determines connection via existing accounts when get_auth_status returns not authenticated', async () => {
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
      expect(spotify.tracks).toBe(0)
    })
  })
})

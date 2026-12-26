/**
 * SplashAndPathValidation.spec.ts
 * TASK-64: Reactive SplashScreen startup transition and robust PathSelector filesystem validation.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import SplashScreen from '@/components/SplashScreen.vue'
import PathSelector from '@/components/settings/PathSelector.vue'
import App from '@/App.vue'
import { resetMocks, mockInvoke } from '../setup'
import { open } from '@tauri-apps/plugin-dialog'
import { getVersion } from '@tauri-apps/api/app'

vi.mock('@tauri-apps/api/app', () => ({ getVersion: vi.fn().mockResolvedValue('0.0.0') }))

describe('SplashScreen.vue & App.vue Startup Lifecycle (TASK-64)', () => {
  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    vi.restoreAllMocks()
  })

  afterEach(() => {
    localStorage.clear()
    vi.restoreAllMocks()
  })


  it('S-78: shows the version of the running app', async () => {
    vi.mocked(getVersion).mockResolvedValueOnce('9.8.7')
    const wrapper = mount(SplashScreen)
    await flushPromises()
    expect(wrapper.get('[data-testid="splash-version"]').text()).toBe('v9.8.7')
  })

  describe('App.vue splash screen reactive lifecycle', () => {

    it('allows retryInitialization to recover and dismiss splash after fixing backend error', async () => {
      let isDbBroken = true

      mockInvoke((cmd) => {
        if (cmd === 'run_health_check') {
          if (isDbBroken) {
            return {
              database_ok: false,
              python_ok: true,
              ffmpeg_available: true,
              chromaprint_available: true,
              services_configured: [],
              errors: ['Connection refused'],
            }
          }
          return {
            database_ok: true,
            python_ok: true,
            ffmpeg_available: true,
            chromaprint_available: true,
            services_configured: ['tidal'],
            errors: [],
          }
        }
        if (cmd === 'get_accounts') return []
        if (cmd === 'get_download_settings') return {}
        return []
      })

      const wrapper = mount(App, {
        global: {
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

      await flushPromises()
      const vm = wrapper.vm as any
      expect(vm.showSplash).toBe(true)
      expect(vm.splashError).toBeTruthy()

      // "Fix" database
      isDbBroken = false

      // Trigger retry
      vm.retryInitialization()
      await flushPromises()

      // Splash must now be dismissed
      expect(vm.showSplash).toBe(false)
      expect(vm.splashError).toBeNull()
    })
  })
})

describe('PathSelector.vue Robust Filesystem & IPC Validation (TASK-64)', () => {
  beforeEach(() => {
    resetMocks()
    vi.restoreAllMocks()
  })

  it.each([
    ['', 'Path is required'],
    ['/music/' + 'a'.repeat(260), 'Path exceeds 255 characters'],
  ])('rejects invalid path %s with validation message', async (path, message) => {
    const wrapper = mount(PathSelector, {
      props: {
        label: 'Music Library',
        modelValue: path,
      },
    })

    const vm = wrapper.vm as any
    const isValid = await vm.validatePath(path)

    expect(isValid).toBe(false)
    expect(vm.validationStatus).toEqual({
      valid: false,
      message,
    })
    await nextTick()
    expect(wrapper.text()).toContain(message)
  })

  it('rejects relative path sequences without calling backend IPC', async () => {
    const invokeSpy = vi.fn()
    mockInvoke(invokeSpy)

    const wrapper = mount(PathSelector, {
      props: {
        label: 'Music Library',
        modelValue: '',
      },
    })

    const vm = wrapper.vm as any

    // Relative path #1
    let isValid = await vm.validatePath('../relative/music')
    expect(isValid).toBe(false)
    expect(vm.validationStatus).toEqual({
      valid: false,
      message: 'Path must be an absolute path',
    })

    // Relative path #2
    isValid = await vm.validatePath('./local_folder')
    expect(isValid).toBe(false)
    expect(vm.validationStatus).toEqual({
      valid: false,
      message: 'Path must be an absolute path',
    })

    // Relative path #3
    isValid = await vm.validatePath('just_a_subfolder')
    expect(isValid).toBe(false)
    expect(vm.validationStatus).toEqual({
      valid: false,
      message: 'Path must be an absolute path',
    })

    // No validate_directory_path IPC invocation for relative paths
    expect(invokeSpy).not.toHaveBeenCalledWith('validate_directory_path', expect.anything())
  })

  it('does not emit change event when handleBlur encounters an invalid path', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'validate_directory_path') {
        return {
          valid: false,
          exists: true,
          is_dir: true,
          is_writable: false,
          available_bytes: 10000,
          drive_mounted: true,
          canonical_path: '/readonly/path',
          error_message: 'Directory is not writable',
        }
      }
      return null
    })

    const wrapper = mount(PathSelector, {
      props: {
        label: 'Target Directory',
        modelValue: '/readonly/path',
      },
    })

    const input = wrapper.find('input[type="text"]')
    await input.trigger('blur')
    await flushPromises()

    // Since the path is not writable/valid, 'change' must NOT be emitted
    const vm = wrapper.vm as any
    expect(vm.validationStatus).toEqual({ valid: false, message: 'Directory is not writable' })
    expect(wrapper.emitted('change')).toBeFalsy()
  })
})

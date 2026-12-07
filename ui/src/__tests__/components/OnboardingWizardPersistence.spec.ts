/**
 * OnboardingWizardPersistence.spec.ts
 * Regression tests for FE-5: the onboarding wizard must persist its choices
 * with the real settings APIs and must not render invented data.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import type { Mock } from 'vitest'
import OnboardingWizard from '@/components/OnboardingWizard.vue'
import { resetMocks, mockInvoke } from '../setup'

vi.mock('@/composables/useToast', () => {
  const error = vi.fn()
  return {
    useToast: () => ({ error, success: vi.fn(), info: vi.fn(), warning: vi.fn() }),
  }
})

import { useToast } from '@/composables/useToast'

const KNOWN_SERVICES = ['qobuz', 'tidal', 'spotify', 'deezer', 'apple_music', 'soundcloud']

interface InvokeCall {
  command: string
  args: Record<string, unknown> | undefined
}

function recordingHandler(calls: InvokeCall[], overrides: Record<string, unknown> = {}) {
  return (command: string, args?: Record<string, unknown>) => {
    calls.push({ command, args })
    if (command in overrides) {
      const value = overrides[command]
      // Errors must reject (invokeCommand propagates rejections), not resolve
      if (value instanceof Error) throw value
      return value
    }
    if (command === 'get_default_download_path') return '/music/library'
    if (command === 'validate_directory_path') {
      return {
        valid: true,
        exists: true,
        is_dir: true,
        is_writable: true,
        available_bytes: 450_000_000_000,
        drive_mounted: true,
        canonical_path: args?.path,
        error_message: null,
      }
    }
    if (command === 'get_folder_settings') {
      return {
        id: 1,
        base_folder: '/music/library',
        folder_template: '{AlbumArtist}/{Album}',
        file_template: '{TrackNumber:pad2} - {Title}',
        artist_separator: ', ',
        replace_spaces_with: null,
        max_path_length: 255,
        fallback_action: 'try_next',
      }
    }
    if (command === 'get_service_import_preferences') {
      return {
        service_name: args?.service,
        favorite_tracks: true,
        favorite_albums: false,
        favorite_artists: false,
        playlists: true,
        purchases: true,
        library_history: true,
        include_appearances: true,
      }
    }
    if (command === 'scan_local_library_with_progress') {
      return { success: true, data: { directory: args?.directory, total_files: 42, tracks: [] } }
    }
    if (command === 'import_from_url') {
      return { service: 'spotify', content_type: 'playlist', id: 'abc', url: args?.url }
    }
    return null
  }
}

async function mountWizard(calls: InvokeCall[], overrides: Record<string, unknown> = {}) {
  mockInvoke(recordingHandler(calls, overrides))
  const wrapper = mount(OnboardingWizard)
  await flushPromises()
  return wrapper
}

describe('OnboardingWizard persistence (FE-5)', () => {
  let calls: InvokeCall[]

  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    vi.restoreAllMocks()
    calls = []
    ;(useToast().error as Mock).mockClear()
  })

  afterEach(() => {
    localStorage.clear()
    vi.restoreAllMocks()
    document.body.innerHTML = ''
  })

  it('sends the selected quality preset to the per-service quality API on completeSetup', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any

    vm.selectedQuality = 'balanced'
    await vm.completeSetup()

    const qualityCalls = calls.filter(c => c.command === 'update_quality_preference')
    expect(qualityCalls.length).toBe(KNOWN_SERVICES.length)
    for (const svc of KNOWN_SERVICES) {
      const call = qualityCalls.find(c => c.args?.serviceName === svc)
      expect(call).toBeTruthy()
      expect(call!.args).toMatchObject({ maxQuality: 'lossless', preferredFormat: 'flac' })
    }

    expect(wrapper.emitted('complete')).toBeTruthy()
  })

  it('never persists or renders a made-up path when the default location cannot be resolved', async () => {
    const wrapper = await mountWizard(calls, { get_default_download_path: null })
    const vm = wrapper.vm as any

    expect(vm.downloadPath).toBe('')

    vm.currentStep = 1
    await wrapper.vm.$nextTick()
    expect(wrapper.text()).not.toContain('C:\\Users')
    expect(wrapper.text()).not.toContain('450 GB')
    expect(wrapper.text()).toContain('No folder selected yet')

    await vm.completeSetup()

    const batch = calls.find(c => c.command === 'save_settings_batch')
    expect(batch).toBeTruthy()
    const settings = batch!.args?.settings as Record<string, string>
    expect(settings.dl_download_path).toBeUndefined()
    expect(settings.download_dir).toBeUndefined()
    // Nothing real to sync into the folder settings table either
    expect(calls.some(c => c.command === 'update_folder_settings')).toBe(false)
    // Without a location there is nothing to measure
    expect(calls.some(c => c.command === 'validate_directory_path')).toBe(false)
  })

  it('persists the selected import options per connected service, preserving unmanaged fields', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any

    const spotify = vm.services.find((s: any) => s.id === 'spotify')
    spotify.connected = true
    vm.importOptions.find((o: any) => o.id === 'playlists').selected = true
    vm.importOptions.find((o: any) => o.id === 'artists').selected = true
    vm.importOptions.find((o: any) => o.id === 'favorites').selected = false
    vm.importOptions.find((o: any) => o.id === 'albums').selected = false

    await vm.completeSetup()

    const importCalls = calls.filter(c => c.command === 'update_service_import_preferences')
    expect(importCalls.length).toBe(1)
    const prefs = importCalls[0].args?.preferences as Record<string, unknown>
    expect(prefs).toMatchObject({
      service_name: 'spotify',
      favorite_tracks: false,
      favorite_albums: false,
      favorite_artists: true,
      playlists: true,
      // fields the wizard does not manage must not be clobbered
      purchases: true,
      library_history: true,
      include_appearances: true,
    })
  })

  it('does NOT finish onboarding when persistence fails: no complete, wizard stays open, retry closes', async () => {
    const wrapper = await mountWizard(calls, {
      save_settings_batch: new Error('db locked'),
      update_quality_preference: new Error('db locked'),
    })
    const vm = wrapper.vm as any
    vm.currentStep = 5
    await wrapper.vm.$nextTick()

    await vm.completeSetup()

    // Ítem 44: las preferencias no se guardaron de verdad, así que el wizard
    // ni se cierra ni emite complete (App.vue no marca el onboarding hecho).
    expect(wrapper.emitted('complete')).toBeFalsy()
    expect(vm.isVisible).toBe(true)
    expect(vm.setupSaveErrors.length).toBeGreaterThan(0)
    expect(useToast().error).toHaveBeenCalled()
    // El fallo se muestra en el paso final para que el usuario pueda reintentar
    expect(wrapper.find('[data-testid="onboarding-save-errors"]').exists()).toBe(true)

    // Reintento con la API funcionando: guarda, espera confirmación y cierra.
    calls.length = 0
    mockInvoke(recordingHandler(calls))
    await vm.completeSetup()
    expect(wrapper.emitted('complete')).toBeTruthy()
    expect(vm.setupSaveErrors).toEqual([])
  })
})

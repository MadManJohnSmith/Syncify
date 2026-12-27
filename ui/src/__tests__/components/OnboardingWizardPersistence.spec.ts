/**
 * OnboardingWizardPersistence.spec.ts
 * Regression tests for FE-5: the onboarding wizard must persist its choices
 * with the real settings APIs and must not render invented data.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import type { Mock } from 'vitest'
import OnboardingWizard from '@/components/OnboardingWizard.vue'
import { open } from '@tauri-apps/plugin-dialog'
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
        base_folder: '',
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
    if (command === 'enqueue_downloads') {
      const url = (args?.request as { url?: string } | undefined)?.url
      return { service: 'spotify', content_type: 'playlist', id: 'abc', url }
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

  it('saves the chosen download location with the download settings KV keys', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any

    vm.downloadPath = '/music/real'
    await vm.completeSetup()

    const batch = calls.find(c => c.command === 'save_settings_batch')
    expect(batch).toBeTruthy()
    expect(batch!.args?.settings).toMatchObject({
      dl_download_path: '/music/real',
      download_dir: '/music/real',
    })
    // The batch sets folder_settings.base_folder itself: no second write to fail.
    expect(calls.some(c => c.command === 'update_folder_settings')).toBe(false)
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

    expect(calls.some(c => c.command === 'save_settings_batch')).toBe(false)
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

  it('#197: no longer persists the retired auto-download favorites KV', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any

    // No service connected: nothing may be written
    await vm.completeSetup()
    expect(calls.filter(c => c.command === 'save_setting')).toHaveLength(0)
    expect(calls.filter(c => c.command === 'update_service_import_preferences')).toHaveLength(0)

    const apple = vm.services.find((s: any) => s.id === 'apple')
    apple.connected = true
    await vm.completeSetup()

    // Retired in #197 (SB02): the auto-download trigger does not exist
    // (PLAN A-04), so the wizard must never (re)create the KV key.
    expect(calls.filter(c => c.command === 'save_setting' && (c.args as { key?: string })?.key === 'dl_auto_download_favorites')).toHaveLength(0)
    // 'apple' must be translated to the backend name 'apple_music'
    const prefs = calls.find(c => c.command === 'update_service_import_preferences')
    expect(prefs).toBeDefined()
    expect((prefs!.args?.preferences as Record<string, unknown>).service_name).toBe('apple_music')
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

  it('hides the space metric when the query fails instead of showing a fake value', async () => {
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'get_default_download_path') return '/music/library'
      if (command === 'validate_directory_path') throw new Error('no disk')
      return null
    })
    const wrapper = mount(OnboardingWizard)
    await flushPromises()
    const vm = wrapper.vm as any

    expect(vm.availableSpaceLabel).toBeNull()
    expect(wrapper.text()).not.toContain('Available space')
  })

  it('scans a local folder through the real library API when no service is connected', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any
    ;(open as Mock).mockResolvedValueOnce('/music/local')

    vm.currentStep = 4
    await wrapper.vm.$nextTick()

    const browse = wrapper.findAll('button').find(b => b.text() === 'Browse')
    expect(browse).toBeTruthy()
    await browse!.trigger('click')
    await flushPromises()

    expect(vm.localFolderPath ?? (vm as any).$refs).toBeTruthy()
    const scan = calls.find(c => c.command === 'scan_local_library_with_progress')
    expect(scan).toBeTruthy()
    expect(scan!.args).toMatchObject({ directory: '/music/local', recursive: true })
    expect(vm.localFolderPath).toBe('/music/local')
    expect(vm.scanStatus).toContain('42')
  })

  it('imports from URL through the real import endpoint when no service is connected', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any

    vm.currentStep = 4
    await wrapper.vm.$nextTick()

    const inputs = wrapper.findAll('input[type="text"]')
    await inputs[1].setValue('https://open.spotify.com/playlist/abc')

    const importBtn = wrapper.findAll('button').find(b => b.text() === 'Import')
    expect(importBtn).toBeTruthy()
    await importBtn!.trigger('click')
    await flushPromises()

    const urlCall = calls.find(c => c.command === 'enqueue_downloads')
    expect(urlCall).toBeTruthy()
    expect(urlCall!.args).toMatchObject({
      request: { target: 'url', url: 'https://open.spotify.com/playlist/abc' },
    })
    expect(vm.urlImportStatus).toContain('Parsed spotify playlist')
  })

  it('ends the tour (instead of showing a placeholder spotlight) when no target elements exist', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any

    vm.currentStep = 5
    await wrapper.vm.$nextTick()
    const checkboxes = wrapper.findAll('input[type="checkbox"]')
    await checkboxes[0].setValue(true) // takeTour

    const startBtn = wrapper.findAll('button').find(b => b.text().includes('Start Using Syncify'))
    await startBtn!.trigger('click')
    await flushPromises()

    // No data-tour elements in the document: the tour cannot point at anything
    // real, so it must end and emit complete rather than hang on a fake overlay.
    expect(vm.showTourOverlay).toBe(false)
    expect(wrapper.emitted('complete')).toBeTruthy()
  })

  const commands = () => calls.map(c => c.command)
  const escape = () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))

  it('S-73: Escape goes back a step instead of throwing the setup away', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any
    vm.currentStep = 4

    escape()
    expect(vm.currentStep).toBe(3)
    expect(wrapper.emitted('skip')).toBeFalsy()
    wrapper.unmount()
  })

  it('S-73: skipping keeps the folder and the picked quality, not what was never seen', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any
    vm.services.find((s: any) => s.id === 'spotify').connected = true
    vm.currentStep = 3
    await wrapper.vm.$nextTick()
    await wrapper.findAll('button.quality-preset')[1].trigger('click')

    await vm.skipSetup()

    expect(calls.find(c => c.command === 'save_settings_batch')!.args?.settings).toMatchObject({ download_dir: '/music/library' })
    expect(calls.find(c => c.command === 'update_quality_preference')!.args).toMatchObject({ maxQuality: 'lossless' })
    expect(commands()).not.toContain('update_service_import_preferences')
    expect(wrapper.emitted('skip')).toBeTruthy()
    wrapper.unmount()
  })

  it('S-73: a failed save keeps the wizard open once; skipping again leaves', async () => {
    const wrapper = await mountWizard(calls, { save_settings_batch: new Error('db locked') })
    const vm = wrapper.vm as any
    vm.currentStep = 1

    await vm.skipSetup()
    expect(wrapper.emitted('skip')).toBeFalsy()
    expect(useToast().error).toHaveBeenCalled()

    await vm.skipSetup()
    expect(wrapper.emitted('skip')).toBeTruthy()
    wrapper.unmount()
  })

  it('S-74: saves the chosen folder before a URL import queues anything', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any
    vm.downloadPath = '/music/picked'
    vm.currentStep = 4
    await wrapper.vm.$nextTick()

    await wrapper.findAll('input[type="text"]')[1].setValue('https://open.spotify.com/playlist/abc')
    await wrapper.findAll('button').find(b => b.text() === 'Import')!.trigger('click')
    await flushPromises()

    const saved = commands().indexOf('save_settings_batch')
    expect(saved).toBeGreaterThanOrEqual(0)
    expect(saved).toBeLessThan(commands().indexOf('enqueue_downloads'))
    expect(calls[saved].args?.settings).toMatchObject({ dl_download_path: '/music/picked' })
    wrapper.unmount()
  })

  it('S-75: each step is saved when it is left, and a saved folder is offered again', async () => {
    const wrapper = await mountWizard(calls, { get_kv_settings: { dl_download_path: '/music/earlier' } })
    const vm = wrapper.vm as any
    expect(vm.downloadPath).toBe('/music/earlier')
    vm.currentStep = 1
    await wrapper.vm.$nextTick()

    await wrapper.findAll('button').find(b => b.text() === 'Next')!.trigger('click')
    await flushPromises()

    expect(commands()).toContain('save_settings_batch')
    wrapper.unmount()
  })

  it('S-77: scans the folder typed in the field', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any
    vm.currentStep = 4
    await wrapper.vm.$nextTick()

    ;(open as Mock).mockClear()
    await wrapper.findAll('input[type="text"]')[0].setValue('/music/typed')
    await wrapper.find('[data-testid="onboarding-scan-typed"]').trigger('click')
    await flushPromises()

    expect(calls.find(c => c.command === 'scan_local_library_with_progress')!.args).toMatchObject({ directory: '/music/typed' })
    expect(open).not.toHaveBeenCalledWith(expect.objectContaining({ title: 'Select Music Folder to Scan' }))
    wrapper.unmount()
  })

  it('S-78: a login error is shown whole and can be copied, and every connected service is listed', async () => {
    const wrapper = await mountWizard(calls)
    const vm = wrapper.vm as any
    const [spotify, , qobuz] = vm.services
    qobuz.error = 'A long provider error that must not be cut off'
    vm.currentStep = 2
    await wrapper.vm.$nextTick()
    const errors = wrapper.find('[data-testid="onboarding-service-errors"]')
    expect(errors.text()).toContain(qobuz.error)
    expect(errors.findAll('button').length).toBeGreaterThan(0)

    spotify.connected = true
    qobuz.connected = true
    vm.currentStep = 5
    await flushPromises()
    expect(wrapper.find('.setup-complete').text()).toContain(`${spotify.name}, ${qobuz.name}`)
    wrapper.unmount()
  })

  const FORMATS: Record<string, string> = { hires: 'flac', lossless: 'flac', high: 'mp3', inherit: 'flac' }
  const rows = (...tiers: string[]) => tiers.map((max_quality, i) => ({
    service_name: KNOWN_SERVICES[i], max_quality, preferred_format: FORMATS[max_quality],
  }))
  const clickNext = async (wrapper: Awaited<ReturnType<typeof mountWizard>>, step: number) => {
    ;(wrapper.vm as any).currentStep = step
    await wrapper.vm.$nextTick()
    await wrapper.findAll('button').find(b => b.text() === 'Next')!.trigger('click')
    await flushPromises()
  }
  const savedTiers = () => calls.filter(c => c.command === 'update_quality_preference').map(c => c.args?.maxQuality)

  it('a resumed setup restores the saved quality preset instead of overwriting it', async () => {
    const wrapper = await mountWizard(calls, { get_quality_preferences: rows('lossless', 'lossless', 'lossless') })
    expect((wrapper.vm as any).selectedQuality).toBe('balanced')

    await clickNext(wrapper, 3)

    expect(savedTiers().length).toBe(KNOWN_SERVICES.length)
    expect(new Set(savedTiers())).toEqual(new Set(['lossless']))
    wrapper.unmount()
  })

  it.each([
    ['mixed per-service choices', rows('lossless', 'high', 'inherit')],
    ['an unreadable table', new Error('db locked')],
  ])('leaves %s alone unless a preset is picked', async (_name, stored) => {
    const wrapper = await mountWizard(calls, { get_quality_preferences: stored })
    await clickNext(wrapper, 3)
    await (wrapper.vm as any).skipSetup()
    expect(savedTiers()).toEqual([])
    wrapper.unmount()
  })

  it('a new install, with every service on inherit, keeps the recommended preset', async () => {
    const wrapper = await mountWizard(calls, { get_quality_preferences: rows('inherit', 'inherit') })
    expect((wrapper.vm as any).selectedQuality).toBe('audiophile')
    wrapper.unmount()
  })

  it('does not write import preferences when they cannot be read', async () => {
    const wrapper = await mountWizard(calls, { get_service_import_preferences: new Error('db locked') })
    const vm = wrapper.vm as any
    vm.services.find((s: any) => s.id === 'spotify').connected = true

    await vm.completeSetup()

    expect(commands()).not.toContain('update_service_import_preferences')
    expect(vm.setupSaveErrors.length).toBe(1)
    expect(wrapper.emitted('complete')).toBeFalsy()
    wrapper.unmount()
  })

  it('after a failed Skip, navigating makes the next Skip try to save again', async () => {
    const wrapper = await mountWizard(calls, { save_settings_batch: new Error('db locked') })
    const vm = wrapper.vm as any
    vm.currentStep = 2
    await vm.skipSetup()
    expect(wrapper.emitted('skip')).toBeFalsy()

    escape()
    calls.length = 0
    mockInvoke(recordingHandler(calls))
    await vm.skipSetup()

    expect(commands()).toContain('save_settings_batch')
    expect(wrapper.emitted('skip')).toBeTruthy()
    wrapper.unmount()
  })

  it('does not replace an unread folder setting with the OS default', async () => {
    const wrapper = await mountWizard(calls, { get_kv_settings: new Error('db locked') })
    const vm = wrapper.vm as any
    expect(vm.downloadPath).toBe('')

    vm.currentStep = 4
    await wrapper.vm.$nextTick()
    await wrapper.findAll('input[type="text"]')[1].setValue('https://open.spotify.com/playlist/abc')
    await wrapper.findAll('button').find(b => b.text() === 'Import')!.trigger('click')
    await flushPromises()

    expect(commands()).not.toContain('save_settings_batch')
    expect(commands()).not.toContain('enqueue_downloads')
    wrapper.unmount()
  })

  const connected = {
    get_accounts: [{ id: 1, service_id: 1, is_active: true }],
    get_services: [{ id: 1, name: 'qobuz' }],
  }
  const savedImports = () => calls
    .filter(c => c.command === 'update_service_import_preferences')
    .map(c => c.args?.preferences as Record<string, unknown>)

  it('a resumed setup shows and keeps the stored import choices', async () => {
    const wrapper = await mountWizard(calls, connected)
    const vm = wrapper.vm as any
    const selected = () => Object.fromEntries(vm.importOptions.map((o: any) => [o.id, o.selected]))
    expect(selected()).toEqual({ favorites: true, playlists: true, albums: false, artists: false })

    await vm.completeSetup()

    expect(savedImports()).toEqual([expect.objectContaining({
      favorite_tracks: true, playlists: true, favorite_albums: false, favorite_artists: false,
    })])
    wrapper.unmount()
  })

  it('seeded all-on preferences keep the wizard defaults until the wizard has saved them', async () => {
    const seeded = {
      service_name: 'qobuz', favorite_tracks: true, favorite_albums: true, favorite_artists: true,
      playlists: true, purchases: false, library_history: false, include_appearances: false,
    }
    const fresh = await mountWizard(calls, { ...connected, get_service_import_preferences: seeded })
    expect((fresh.vm as any).importOptions.find((o: any) => o.id === 'playlists').selected).toBe(false)
    fresh.unmount()

    const resumed = await mountWizard(calls, {
      ...connected,
      get_service_import_preferences: seeded,
      get_kv_settings: { onboarding_imports_saved: 'qobuz' },
    })
    expect((resumed.vm as any).importOptions.find((o: any) => o.id === 'playlists').selected).toBe(true)
    resumed.unmount()
  })

  it('does not restore a preset whose format was customised', async () => {
    const custom = rows('lossless', 'lossless').map(row => ({ ...row, preferred_format: 'alac' }))
    const wrapper = await mountWizard(calls, { get_quality_preferences: custom })
    await clickNext(wrapper, 3)

    expect((wrapper.vm as any).selectedQuality).toBe('')
    expect(savedTiers()).toEqual([])
    wrapper.unmount()
  })

  it('prefers the folder settings over a stale download path key', async () => {
    const wrapper = await mountWizard(calls, {
      get_folder_settings: { base_folder: '/music/current' },
      get_kv_settings: { dl_download_path: '/music/stale' },
    })
    expect((wrapper.vm as any).downloadPath).toBe('/music/current')
    wrapper.unmount()
  })

  it('a failed folder read can be retried', async () => {
    const wrapper = await mountWizard(calls, { get_folder_settings: new Error('db locked') })
    const vm = wrapper.vm as any
    expect(vm.downloadPath).toBe('')
    vm.currentStep = 1
    await wrapper.vm.$nextTick()

    mockInvoke(recordingHandler(calls, { get_folder_settings: { base_folder: '/music/back' } }))
    await wrapper.find('[data-testid="onboarding-folder-retry"]').trigger('click')
    await flushPromises()

    expect(vm.downloadPath).toBe('/music/back')
    expect(wrapper.find('[data-testid="onboarding-folder-read-failed"]').exists()).toBe(false)
    wrapper.unmount()
  })
})

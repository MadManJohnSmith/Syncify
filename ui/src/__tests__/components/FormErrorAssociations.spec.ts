import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import axe from 'axe-core'
import SettingsDownloads from '@/views/settings/SettingsDownloads.vue'
import SettingsSync from '@/views/settings/SettingsSync.vue'
import TidalLoginPanel from '@/components/TidalLoginPanel.vue'
import SettingsScrobbling from '@/views/settings/SettingsScrobbling.vue'
import LibraryView from '@/views/LibraryView.vue'
import type { ScrobbleStatus } from '@/api/settings'
import { mockInvoke, resetMocks } from '@/__tests__/setup'

vi.mock('@/utils/openExternal', () => ({
  openExternal: vi.fn().mockResolvedValue(undefined),
}))

const FORM_ERROR_AXE_OPTIONS: axe.RunOptions = {
  runOnly: {
    type: 'rule',
    values: [
      'aria-valid-attr',
      'aria-valid-attr-value',
      'aria-allowed-attr',
      'aria-roles',
      'duplicate-id-aria',
      'label',
      'select-name',
    ],
  },
}

async function expectAxeClean(container: Element) {
  const results = await axe.run(container, FORM_ERROR_AXE_OPTIONS)
  expect(results.violations).toEqual([])
}

function describedByTokens(el: Element): string[] {
  const raw = el.getAttribute('aria-describedby')
  return raw ? raw.trim().split(/\s+/).filter(Boolean) : []
}

function makeScrobbleStatus(overrides?: {
  lastfm?: Partial<ScrobbleStatus['lastfm']>
  listenbrainz?: Partial<ScrobbleStatus['listenbrainz']>
}): ScrobbleStatus {
  return {
    lastfm: {
      enabled: false,
      apiKeyConfigured: false,
      apiKeyMasked: null,
      apiSecretConfigured: false,
      apiSecretMasked: null,
      sessionConfigured: false,
      username: null,
      authPaused: false,
      pendingCount: 0,
      ...overrides?.lastfm,
    },
    listenbrainz: {
      enabled: false,
      tokenConfigured: false,
      tokenMasked: null,
      username: null,
      authPaused: false,
      pendingCount: 0,
      ...overrides?.listenbrainz,
    },
  }
}

describe('Form error accessibility (useFieldError + WCAG 2.2 SC 3.3.1 & SC 1.3.1)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  it('SettingsDownloads wires template, artist-separator, and max-path-length errors while preserving hints and passes axe-core', async () => {
    mockInvoke((command) => {
      if (command === 'get_folder_settings') {
        return {
          id: 1,
          base_folder: '/Users/tardis/Music/Syncify',
          folder_template: '{AlbumArtist}/{Album}',
          file_template: '{TrackNumber:pad2} - {Title}',
          artist_separator: ', ',
          replace_spaces_with: null,
          max_path_length: 255,
          fallback_action: 'try_next',
        }
      }
      if (command === 'update_folder_settings') return null
      if (command === 'get_quality_preferences') return []
      if (command === 'get_kv_settings') return {}
      if (command === 'get_default_download_path') return '/Users/tardis/Music/Syncify'
      if (command === 'get_audio_processing_settings') return null
      return null
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(SettingsDownloads, {
      attachTo: host,
      global: {
        stubs: {
          AutoDownloadNewFavoritesToggle: true,
          SilenceTrimSection: true,
          RejectedDownloadsSection: true,
        },
      },
    })
    await flushPromises()

    const folderInput = wrapper.get('[data-testid="folder-template-input"]')
    const fileInput = wrapper.get('[data-testid="file-template-input"]')
    const separatorInput = wrapper.get('input[placeholder=", "]')
    const maxPathInput = wrapper.get('[data-testid="max-path-length-input"]')

    // Valid state: omit aria-invalid and preserve non-error hint IDs only.
    expect(folderInput.attributes('aria-invalid')).toBeUndefined()
    expect(folderInput.attributes('aria-describedby')).toBeUndefined()
    expect(fileInput.attributes('aria-invalid')).toBeUndefined()
    expect(fileInput.attributes('aria-describedby')).toBeUndefined()

    const hintId = `${separatorInput.attributes('id')}-hint`
    expect(separatorInput.attributes('aria-invalid')).toBeUndefined()
    expect(describedByTokens(separatorInput.element)).toEqual([hintId])

    expect(maxPathInput.attributes('aria-invalid')).toBeUndefined()
    expect(maxPathInput.attributes('aria-describedby')).toBeUndefined()
    await expectAxeClean(wrapper.element)

    // Invalid template + unknown variable: both IDs linked in aria-describedby.
    await folderInput.setValue('../{BadVar}')
    await folderInput.trigger('blur')
    await flushPromises()

    const templateError = wrapper.get('[data-testid="template-error"]')
    const unknownVarAlert = wrapper.get('[data-testid="unknown-template-variables"]')
    const templateErrorId = templateError.attributes('id')
    const unknownVarId = unknownVarAlert.attributes('id')
    expect(templateErrorId).toBeTruthy()
    expect(unknownVarId).toBeTruthy()
    expect(templateError.attributes('role')).toBe('alert')
    expect(unknownVarAlert.attributes('role')).toBe('alert')
    expect(folderInput.attributes('aria-invalid')).toBe('true')
    expect(fileInput.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(folderInput.element)).toEqual([templateErrorId, unknownVarId])
    expect(describedByTokens(fileInput.element)).toEqual([templateErrorId, unknownVarId])

    // Invalid artist separator: preserves hint ID alongside error ID.
    await separatorInput.setValue('')
    await separatorInput.trigger('change')
    await flushPromises()

    const separatorErrorId = `${separatorInput.attributes('id')}-error`
    const separatorError = wrapper.get(`#${separatorErrorId}`)
    expect(separatorError.attributes('role')).toBe('alert')
    expect(separatorInput.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(separatorInput.element)).toEqual([separatorErrorId, hintId])

    // Invalid max path length: links error ID.
    await maxPathInput.setValue('10')
    await maxPathInput.trigger('change')
    await flushPromises()

    const maxPathErrorId = `${maxPathInput.attributes('id')}-error`
    const maxPathError = wrapper.get(`#${maxPathErrorId}`)
    expect(maxPathError.attributes('role')).toBe('alert')
    expect(maxPathInput.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(maxPathInput.element)).toEqual([maxPathErrorId])

    await expectAxeClean(wrapper.element)

    // Restoring valid values clears aria-invalid and error IDs while preserving hint.
    await separatorInput.setValue('; ')
    await separatorInput.trigger('change')
    await maxPathInput.setValue('255')
    await maxPathInput.trigger('change')
    await flushPromises()
    expect(separatorInput.attributes('aria-invalid')).toBeUndefined()
    expect(describedByTokens(separatorInput.element)).toEqual([hintId])
    expect(maxPathInput.attributes('aria-invalid')).toBeUndefined()
    expect(maxPathInput.attributes('aria-describedby')).toBeUndefined()

    wrapper.unmount()
  })

  it('SettingsSync wires #rate-limit-delay error via useFieldError and passes axe-core', async () => {
    mockInvoke((command) => {
      if (command === 'get_sync_settings') {
        return {
          id: 1,
          auto_sync_enabled: false,
          sync_interval_value: 60,
          sync_interval_unit: 'minutes',
          sync_on_startup: false,
          background_download: true,
          max_concurrent_downloads: 3,
          rate_limit_delay_ms: 500,
          pause_on_metered: true,
          pause_on_low_battery: true,
        }
      }
      if (command === 'get_service_preferences') return []
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_effective_download_preferences') return { maxConcurrentDownloads: 3 }
      if (command === 'get_sync_scheduler_state') {
        return {
          auto_sync_enabled: false,
          paused: true,
          pause_cause: 'auto_sync_disabled',
          accounts: [],
          templates: [],
        }
      }
      if (command === 'update_sync_settings') return null
      return null
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(SettingsSync, {
      attachTo: host,
      global: { stubs: { RouterLink: true, DownloadConcurrencySection: true } },
    })
    await flushPromises()

    const input = wrapper.get('#rate-limit-delay')
    expect(input.attributes('aria-invalid')).toBeUndefined()
    expect(input.attributes('aria-describedby')).toBeUndefined()
    await expectAxeClean(wrapper.element)

    await input.setValue('9999')
    await input.trigger('change')
    await flushPromises()

    const errorEl = wrapper.get('[data-testid="rate-limit-delay-error"]')
    const errorId = errorEl.attributes('id')
    expect(errorId).toBe('rate-limit-delay-error')
    expect(errorEl.attributes('role')).toBe('alert')
    expect(input.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(input.element)).toEqual([errorId])
    await expectAxeClean(wrapper.element)

    await input.setValue('500')
    await input.trigger('change')
    await flushPromises()
    expect(input.attributes('aria-invalid')).toBeUndefined()
    expect(input.attributes('aria-describedby')).toBeUndefined()

    wrapper.unmount()
  })

  it('TidalLoginPanel wires tidal-login-redirect error via useFieldError and passes axe-core', async () => {
    mockInvoke((command) => {
      if (command === 'get_tidal_login_link') return 'https://login.tidal.com/authorize?client_id=test'
      if (command === 'tidal_login_fallback_offered') return true
      if (command === 'submit_tidal_login_redirect') throw new Error('Invalid redirect code')
      return null
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(TidalLoginPanel, {
      attachTo: host,
      props: { profileKey: 'pk-tidal' },
    })
    await flushPromises()

    const input = wrapper.get('[data-testid="tidal-login-redirect"]')
    expect(input.attributes('aria-invalid')).toBeUndefined()
    expect(input.attributes('aria-describedby')).toBeUndefined()
    await expectAxeClean(wrapper.element)

    await input.setValue('https://tidal.com/android/login/auth?code=bad')
    await wrapper.get('[data-testid="tidal-login-submit"]').trigger('click')
    await flushPromises()

    const alert = wrapper.get('[role="alert"]')
    const alertId = alert.attributes('id')
    expect(alertId).toBeTruthy()
    expect(input.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(input.element)).toEqual([alertId])
    await expectAxeClean(wrapper.element)

    wrapper.unmount()
  })

  it('SettingsScrobbling wires Last.fm and ListenBrainz inputs to shared error banners via useFieldError and passes axe-core', async () => {
    const status = makeScrobbleStatus()
    mockInvoke((command) => {
      if (command === 'get_scrobble_status') return status
      if (command === 'get_lastfm_api_key_status') {
        return { configured: false, masked: null, source: 'none' }
      }
      if (command === 'set_lastfm_api_key') throw new Error('Rejected Last.fm API key')
      if (command === 'set_lastfm_api_secret') throw new Error('Rejected Last.fm API secret')
      if (command === 'validate_and_save_listenbrainz_token') throw new Error('Invalid ListenBrainz token')
      return null
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(SettingsScrobbling, { attachTo: host })
    await flushPromises()

    const apiKeyInput = wrapper.get('[data-testid="lastfm-api-key-input"]')
    const apiSecretInput = wrapper.get('[data-testid="lastfm-api-secret-input"]')
    const lbTokenInput = wrapper.get('[data-testid="listenbrainz-token-input"]')

    expect(apiKeyInput.attributes('aria-invalid')).toBeUndefined()
    expect(apiKeyInput.attributes('aria-describedby')).toBeUndefined()
    expect(apiSecretInput.attributes('aria-invalid')).toBeUndefined()
    expect(apiSecretInput.attributes('aria-describedby')).toBeUndefined()
    expect(lbTokenInput.attributes('aria-invalid')).toBeUndefined()
    expect(lbTokenInput.attributes('aria-describedby')).toBeUndefined()
    await expectAxeClean(wrapper.element)

    // Failing API key save marks only the API key input invalid and links errors.lastfm.
    await apiKeyInput.setValue('bad-key')
    await wrapper.get('[data-testid="lastfm-api-key-save"]').trigger('click')
    await flushPromises()

    const lastfmError = wrapper.get('[data-testid="lastfm-error"]')
    const lastfmErrorId = lastfmError.attributes('id')
    expect(lastfmErrorId).toBeTruthy()
    expect(lastfmError.attributes('role')).toBe('alert')
    expect(apiKeyInput.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(apiKeyInput.element)).toEqual([lastfmErrorId])
    expect(apiSecretInput.attributes('aria-invalid')).toBeUndefined()
    expect(apiSecretInput.attributes('aria-describedby')).toBeUndefined()

    // Failing API secret save targets only the API secret input.
    await apiSecretInput.setValue('bad-secret')
    await wrapper.get('[data-testid="lastfm-api-secret-save"]').trigger('click')
    await flushPromises()

    expect(apiSecretInput.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(apiSecretInput.element)).toEqual([lastfmErrorId])
    expect(apiKeyInput.attributes('aria-invalid')).toBeUndefined()

    // Failing ListenBrainz token validation marks token input invalid and links errors.listenbrainz.
    await lbTokenInput.setValue('bad-token')
    await wrapper.get('[data-testid="listenbrainz-connect-btn"]').trigger('click')
    await flushPromises()

    const lbError = wrapper.get('[data-testid="listenbrainz-error"]')
    const lbErrorId = lbError.attributes('id')
    expect(lbErrorId).toBeTruthy()
    expect(lbError.attributes('role')).toBe('alert')
    expect(lbTokenInput.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(lbTokenInput.element)).toEqual([lbErrorId])

    await expectAxeClean(wrapper.element)
    wrapper.unmount()
  })

  it('LibraryView wires batch metadata modal errors in step 1 and step 2 with role="alert" and stable id, and passes axe-core', async () => {
    const track = {
      id: 1,
      title: 'Track 1',
      artist: 'Artist 1',
      album: 'Album 1',
      duration_ms: 210000,
      source: 'local',
      file_path: '/music/track1.flac',
      format: 'FLAC',
      quality: 'FLAC',
      is_favorite: false,
      download_status: 'downloaded',
    }
    let failExecute = false

    mockInvoke((command) => {
      if (command === 'query_library') {
        return { tracks: [track], total: 1, offset: 0, limit: 100, has_more: false }
      }
      if (command === 'preview_library_action') {
        return {
          label: 'Edit metadata',
          total: 1,
          eligible: 1,
          omissions: [],
        }
      }
      if (command === 'run_library_action') {
        if (failExecute) throw new Error('Disk is read-only')
        return {
          total: 1,
          processed: 1,
          succeeded: 1,
          failed: 0,
          skipped: 0,
          blocks: 1,
          blocksFailed: 0,
          recalculated: false,
          errors: [],
          omissions: [],
        }
      }
      return null
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(LibraryView, {
      attachTo: host,
      global: { stubs: { Teleport: true } },
    })
    await flushPromises()

    await wrapper.findAll('input[type="checkbox"]')[1].trigger('click')
    await flushPromises()
    await wrapper.get('[data-testid="library-batch-edit-metadata"]').trigger('click')
    await flushPromises()

    const dialog = document.querySelector('[data-testid="library-metadata-edit-dialog"]')
    expect(dialog).not.toBeNull()

    // Enable Genre and Explicit (select), leave Genre empty.
    await wrapper.get('[data-testid="metadata-edit-toggle-genre"]').setValue(true)
    await wrapper.get('[data-testid="metadata-edit-toggle-explicit"]').setValue(true)
    await flushPromises()

    const genreInput = wrapper.get('[data-testid="metadata-edit-value-genre"]')
    const explicitSelect = wrapper.get('[data-testid="metadata-edit-value-explicit"]')
    const disabledTitleInput = wrapper.get('[data-testid="metadata-edit-value-title"]')

    // Valid state before submission.
    expect(genreInput.attributes('aria-invalid')).toBeUndefined()
    expect(genreInput.attributes('aria-describedby')).toBeUndefined()
    expect(explicitSelect.attributes('aria-invalid')).toBeUndefined()
    expect(explicitSelect.attributes('aria-describedby')).toBeUndefined()
    await expectAxeClean(dialog!)

    // Trigger Step 1 validation error.
    await wrapper.get('[data-testid="metadata-edit-preview"]').trigger('click')
    await flushPromises()

    const step1Error = wrapper.get('[data-testid="metadata-edit-error"]')
    const errorId = step1Error.attributes('id')
    expect(errorId).toBeTruthy()
    expect(step1Error.attributes('role')).toBe('alert')
    expect(genreInput.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(genreInput.element)).toEqual([errorId])
    expect(explicitSelect.attributes('aria-invalid')).toBe('true')
    expect(describedByTokens(explicitSelect.element)).toEqual([errorId])
    // Disabled inputs remain untouched.
    expect(disabledTitleInput.attributes('aria-invalid')).toBeUndefined()
    expect(disabledTitleInput.attributes('aria-describedby')).toBeUndefined()
    await expectAxeClean(dialog!)

    // Fixing the value clears the error and aria attributes automatically.
    await genreInput.setValue('Ambient')
    await flushPromises()
    expect(wrapper.find('[data-testid="metadata-edit-error"]').exists()).toBe(false)
    expect(genreInput.attributes('aria-invalid')).toBeUndefined()
    expect(genreInput.attributes('aria-describedby')).toBeUndefined()

    // Proceed to Step 2 and verify Step 2 error renders with role="alert" and same stable id.
    await wrapper.get('[data-testid="metadata-edit-preview"]').trigger('click')
    await flushPromises()
    failExecute = true
    await wrapper.get('[data-testid="metadata-edit-run"]').trigger('click')
    await flushPromises()

    const step2Error = wrapper.get('[data-testid="metadata-edit-error"]')
    expect(step2Error.attributes('id')).toBe(errorId)
    expect(step2Error.attributes('role')).toBe('alert')
    await expectAxeClean(wrapper.get('[data-testid="library-metadata-edit-dialog"]').element)

    wrapper.unmount()
  })
})

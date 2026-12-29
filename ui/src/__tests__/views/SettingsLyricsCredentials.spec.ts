/**
 * SettingsLyricsCredentials.spec.ts (LY04b, #419)
 *
 * The Settings panel must save and clear a source credential, show only the
 * mask (never the secret), and render the probe's three outcomes with reason.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import SettingsLyricsCredentials from '@/views/settings/SettingsLyricsCredentials.vue'

const SECRET = 'AQB_secret_sp_dc_9876'

function statusFor(providerId: string, configured: boolean, source: 'settings' | 'env' | 'none') {
  const required = providerId === 'spotify_color'
  return {
    provider_id: providerId,
    setting_key: required
      ? 'lyrics_source_spotify_sp_dc'
      : 'lyrics_source_musixmatch_usertoken',
    credential_required: required,
    configured,
    masked: configured ? '••••9876' : null,
    source,
  }
}

describe('SettingsLyricsCredentials', () => {
  let saved: boolean
  let calls: Array<{ cmd: string; args?: Record<string, unknown> }>
  let probeStatus: string

  beforeEach(() => {
    resetMocks()
    saved = false
    probeStatus = 'ok'
    calls = []
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      const providerId = (args?.providerId as string) ?? 'spotify_color'
      if (cmd === 'get_lyrics_source_credential_status') {
        return saved ? statusFor(providerId, true, 'settings') : statusFor(providerId, false, 'none')
      }
      if (cmd === 'save_lyrics_source_credential') {
        saved = true
        return statusFor(providerId, true, 'settings')
      }
      if (cmd === 'clear_lyrics_source_credential') {
        saved = false
        return statusFor(providerId, false, 'none')
      }
      if (cmd === 'test_lyrics_source') {
        return {
          provider_id: 'spotify_color',
          status: probeStatus,
          detail: probeStatus === 'source_unavailable' ? 'HTTP 503 from source' : null,
        }
      }
      return null
    })
  })

  it('saves the pasted credential on leaving the field and shows only the mask', async () => {
    const wrapper = mount(SettingsLyricsCredentials)
    await flushPromises()

    const input = wrapper.get('[data-testid="credential-input-spotify_color"]')
    // `setValue` dispara `change`, lo mismo que perder el foco o pulsar Enter.
    await input.setValue(SECRET)
    await flushPromises()

    const save = calls.find(c => c.cmd === 'save_lyrics_source_credential')
    expect(save?.args).toEqual({ providerId: 'spotify_color', credential: SECRET })
    expect(wrapper.get('[data-testid="credential-status-spotify_color"]').text()).toContain('Saved')
    expect(wrapper.get('[data-testid="credential-status-spotify_color"]').text()).toContain('••••9876')
    expect(wrapper.html()).not.toContain(SECRET)
    expect((input.element as HTMLInputElement).value).toBe('')
  })

  it('reports a backend failure on save without leaving the form silent', async () => {
    mockInvoke((cmd, args) => {
      if (cmd === 'get_lyrics_source_credential_status') {
        return statusFor((args?.providerId as string) ?? 'spotify_color', false, 'none')
      }
      if (cmd === 'save_lyrics_source_credential') throw new Error('Could not encrypt the credential')
      return null
    })
    const wrapper = mount(SettingsLyricsCredentials)
    await flushPromises()

    await wrapper.get('[data-testid="credential-input-spotify_color"]').setValue('x')
    await flushPromises()

    expect(wrapper.get('[data-testid="credential-error-spotify_color"]').text()).toContain('Could not encrypt')
  })

  it('validates before saving and never saves an empty or spaced credential', async () => {
    const wrapper = mount(SettingsLyricsCredentials)
    await flushPromises()
    const input = wrapper.get('[data-testid="credential-input-spotify_color"]')

    await input.setValue('   ')
    await input.setValue('two words')
    await flushPromises()

    expect(calls.some(c => c.cmd === 'save_lyrics_source_credential')).toBe(false)
    const errorEl = wrapper.get('[data-testid="credential-error-spotify_color"]')
    expect(errorEl.text()).toContain('spaces')
    expect(errorEl.attributes('role')).toBe('alert')
    expect(errorEl.attributes('id')).toBe('credential-error-spotify_color')
    expect(input.attributes('aria-invalid')).toBe('true')
    expect(input.attributes('aria-describedby')).toBe('credential-error-spotify_color')
  })

  it('announces probe results via a polite status live region', async () => {
    const wrapper = mount(SettingsLyricsCredentials)
    await flushPromises()

    await wrapper.get('[data-testid="test-source-spotify_color"]').trigger('click')
    await flushPromises()

    const probeEl = wrapper.get('[data-testid="probe-status-spotify_color"]')
    expect(probeEl.attributes('role')).toBe('status')
    expect(probeEl.attributes('aria-live')).toBe('polite')
  })
})

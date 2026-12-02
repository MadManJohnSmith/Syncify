/**
 * #546: el login PKCE de Tidal se puede terminar en cualquier navegador.
 *
 * Mientras el intento sigue vivo, la tarjeta de Tidal muestra el enlace de
 * autorización (para abrirlo en otro navegador o en el móvil) y un campo para
 * pegar la dirección final; «Finish» la manda al intento en curso y un error
 * del backend se ve junto al campo.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import type { Service, ServiceStatus } from '@/api/types'
import AccountsView from '@/views/AccountsView.vue'

const SERVICES: Service[] = [
  { id: 1, name: 'spotify', supports_download: 0, max_quality: 'lossy' },
  { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  { id: 3, name: 'tidal', supports_download: 1, max_quality: 'hires' },
  { id: 4, name: 'deezer', supports_download: 1, max_quality: 'lossless' },
  { id: 5, name: 'soundcloud', supports_download: 1, max_quality: 'lossless' },
  { id: 6, name: 'apple_music', supports_download: 0, max_quality: 'lossless' },
]

function disconnectedStatuses(): ServiceStatus[] {
  return SERVICES.map(service => ({
    name: service.name,
    connected: false,
    account_email: null,
    library_count: 0,
    favorites_count: 0,
    playlists_count: 0,
    last_synced: null,
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  }))
}


const LINK = 'https://login.tidal.com/authorize?client_id=x&code_challenge=y'
const REDIRECT = 'https://tidal.com/android/login/auth?code=abc123'

function install(calls: Array<{ command: string; args?: Record<string, unknown> }>, submitError?: string) {
  mockInvoke((command, args) => {
    calls.push({ command, args })
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return []
    if (command === 'get_service_statuses') return disconnectedStatuses()
    if (command === 'refresh_account_identities') return { checked: 0, updated: 0, unresolved: 0 }
    if (command === 'start_account_login') return { service: args?.service, profile_key: 'pk-tidal' }
    if (command === 'get_tidal_login_link') return LINK
    if (command === 'submit_tidal_login_redirect') {
      if (submitError) throw new Error(submitError)
      return null
    }
    if (command === 'get_sync_settings' || command === 'get_download_settings') return {}
    return []
  })
}

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
})

describe('Tidal PKCE login finished in another browser (#546)', () => {
  it('shows the sign-in link and sends the pasted address to the running attempt', async () => {
    const calls: Array<{ command: string; args?: Record<string, unknown> }> = []
    install(calls)
    const wrapper = mount(AccountsView, { global: { stubs: { SpotifyApiConfigCard: true } } })
    await flushPromises()

    await wrapper.find('[data-testid="connect-service-tidal"]').trigger('click')
    await flushPromises()

    const panel = wrapper.find('[data-testid="tidal-login-browser"]')
    expect(panel.exists()).toBe(true)
    expect((wrapper.find('[data-testid="tidal-login-link"]').element as HTMLInputElement).value).toBe(LINK)
    expect(calls.find(c => c.command === 'get_tidal_login_link')?.args).toEqual({ profileKey: 'pk-tidal' })

    await wrapper.find('[data-testid="tidal-login-redirect"]').setValue(REDIRECT)
    await wrapper.find('[data-testid="tidal-login-submit"]').trigger('click')
    await flushPromises()

    expect(calls.find(c => c.command === 'submit_tidal_login_redirect')?.args).toEqual({
      profileKey: 'pk-tidal',
      redirectUrl: REDIRECT,
    })
    wrapper.unmount()
  })

  it('shows the backend message when the pasted address is not the Tidal redirect', async () => {
    install([], 'That is not the final Tidal address')
    const wrapper = mount(AccountsView, { global: { stubs: { SpotifyApiConfigCard: true } } })
    await flushPromises()
    await wrapper.find('[data-testid="connect-service-tidal"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-testid="tidal-login-redirect"]').setValue('https://tidal.com/browse')
    await wrapper.find('[data-testid="tidal-login-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[role="alert"]').text()).toContain('not the final Tidal address')
    wrapper.unmount()
  })

  it('shows nothing extra for the other services', async () => {
    install([])
    const wrapper = mount(AccountsView, { global: { stubs: { SpotifyApiConfigCard: true } } })
    await flushPromises()
    await wrapper.find('[data-testid="connect-service-deezer"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(false)
    wrapper.unmount()
  })
})

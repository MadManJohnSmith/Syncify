/**
 * Accounts empty state (A02 / issue #93, ADR-0007 decision 15).
 *
 * Covers the product contract:
 *  - With zero accounts the screen itself is the empty state: six service
 *    cards with a Connect button, no separate welcome wizard.
 *  - Connect opens the in-app webview login (`start_account_login`, issue #84),
 *    not the legacy bridge/browser auth.
 *  - When the first account is saved, the same mounted view refreshes in place
 *    and shows the account; no reload or remount.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import { TauriEvents } from '@/api/tauri'
import { useToast } from '@/composables/useToast'
import { resetLiveAnnouncer, useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import type { Account, Service, ServiceStatus } from '@/api/types'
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

const FIRST_ACCOUNT: Account = {
  id: 701,
  service_id: 2,
  service_name: 'qobuz',
  display_name: 'Ana Qobuz',
  email: 'ana@qobuz.example',
  is_active: true,
  state: 'enabled',
  last_synced: null,
  created_at: '2026-11-18T10:00:00Z',
  credentials_invalid: false,
  invalid_reason: null,
  last_auth_error: null,
}

interface InvokeCall {
  command: string
  args?: Record<string, unknown>
}

interface LoginStartReply {
  service: unknown
  profile_key: string
}

function installBackend(state: {
  accounts: Account[]
  statuses: ServiceStatus[]
  calls: InvokeCall[]
  spotifyConfigured?: boolean
  startReply?: 'immediate' | 'deferred'
  resolveStart?: (reply: LoginStartReply) => void
  /** Si el intento sigue vivo en el registro del backend (#565). */
  attemptAlive?: boolean
  /** Cuenta que solo aparece en una lectura POSTERIOR de `get_accounts`: el
   *  intento guardó la cuenta y su evento se perdió (#565). */
  savedOnRefresh?: Account
  /** Desenlace guardado por el backend para un intento ya cerrado (#576). */
  recordedOutcome?: { outcome: string; payload: Record<string, unknown> } | null
  /** El backend ya ofreció el navegador del sistema para Tidal (#765). */
  tidalFallbackOffered?: boolean
  /** Motivo con el que falla la lectura de cuentas (#894). */
  accountsError?: string
}) {
  let accountsReads = 0
  mockInvoke((command, args) => {
    state.calls.push({ command, args })
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') {
      if (state.accountsError) return Promise.reject(state.accountsError)
      accountsReads++
      return accountsReads > 1 && state.savedOnRefresh
        ? [...state.accounts, state.savedOnRefresh]
        : state.accounts
    }
    if (command === 'get_service_statuses') return state.statuses
    if (command === 'get_service_preferences') return []
    if (command === 'get_service_sync_settings') return []
    if (command === 'get_sync_settings') {
      return {
        id: 1,
        auto_sync_enabled: true,
        sync_interval_value: 1,
        sync_interval_unit: 'hours',
        sync_on_startup: true,
        background_download: true,
        max_concurrent_downloads: 3,
        rate_limit_delay_ms: 500,
        pause_on_metered: true,
        pause_on_low_battery: true,
      }
    }
    if (command === 'get_download_settings') return {}
    if (command === 'refresh_account_identities') {
      return { checked: 0, updated: 0, unresolved: 0 }
    }
    if (command === 'get_kv_settings') {
      return state.spotifyConfigured
        ? { spotify_client_id: 'spotify-id', spotify_client_secret: '****abcd', spotify_redirect_uri: '' }
        : {}
    }
    if (command === 'start_account_login') {
      const reply = { service: args?.service, profile_key: 'pk-empty-state' }
      if (state.startReply === 'deferred') {
        return new Promise<LoginStartReply>(resolve => {
          state.resolveStart = resolve
        })
      }
      return reply
    }
    if (command === 'account_login_active') {
      // #565: la vista pregunta si el intento sigue vivo antes de ofrecer «Cancel».
      return state.attemptAlive ?? true
    }
    if (command === 'account_login_outcome') return state.recordedOutcome ?? null
    if (command === 'get_tidal_login_link') return 'https://login.tidal.com/authorize?client_id=test'
    if (command === 'submit_tidal_login_redirect') return null
    if (command === 'open_tidal_login_in_browser') return null
    if (command === 'tidal_login_fallback_offered') return state.tidalFallbackOffered ?? false
    if (command === 'cancel_account_login') {
      // Igual que el backend: cancelar un intento ya terminado NO es un error,
      // responde `cancelled: false` (#565).
      return { cancelled: state.attemptAlive ?? true, profile_key: args?.profileKey }
    }
    return []
  })
}

async function mountAccounts(): Promise<VueWrapper> {
  const wrapper = mount(AccountsView, {
    global: { stubs: { SpotifyApiConfigCard: true } },
  })
  await flushPromises()
  return wrapper
}

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  document.body.innerHTML = ''
})

describe('Accounts empty state (#93)', () => {

  it('Connect opens the in-app webview login, not the legacy bridge auth', async () => {
    const state = { accounts: [], statuses: disconnectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()

    const loginCall = state.calls.find(call => call.command === 'start_account_login')
    expect(loginCall?.args).toEqual({ service: 'qobuz' })
    expect(state.calls.some(call => call.command === 'start_auth_and_save')).toBe(false)
    expect(state.calls.some(call => call.command === 'spotify_auth_webview')).toBe(false)

    // Close the attempt so the pending promise does not outlive the test.
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_CANCELLED, { profile_key: 'pk-empty-state' })
    await flushPromises()
  })

  it('explains the missing Spotify API credentials instead of a mute Connect', async () => {
    const state = { accounts: [], statuses: disconnectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-spotify"]').trigger('click')
    await flushPromises()

    // #597: no login attempt is started without credentials…
    expect(state.calls.some(call => call.command === 'start_account_login')).toBe(false)
    // …the credentials panel opens with the instructions…
    expect(document.body.querySelector('[data-testid="spotify-api-section"]')).not.toBeNull()
    // …and the status was read so the user is told where to enter them.
    expect(state.calls.some(call => call.command === 'get_kv_settings')).toBe(true)
  })

  it('shows the first account in place when the login completes, without remounting', async () => {
    const state = {
      accounts: [] as Account[],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
    }
    installBackend(state)
    const wrapper = await mountAccounts()
    expect(wrapper.find('[data-testid="accounts-empty-state"]').exists()).toBe(true)

    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()

    // The backend saves the account before announcing the completed attempt.
    state.accounts = [FIRST_ACCOUNT]
    state.statuses = disconnectedStatuses().map(status =>
      status.name === 'qobuz'
        ? { ...status, connected: true, account_email: FIRST_ACCOUNT.email }
        : status,
    )
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, {
      profile_key: 'pk-empty-state',
      account_id: FIRST_ACCOUNT.id,
    })
    await flushPromises()

    expect(wrapper.find('[data-testid="accounts-empty-state"]').exists()).toBe(false)
    const row = wrapper.find(`[data-testid="account-row-${FIRST_ACCOUNT.id}"]`)
    expect(row.exists()).toBe(true)
    expect(row.text()).toContain('Ana Qobuz')

    const qobuzCard = wrapper.findAll('.service-card').find(card => card.text().includes('Qobuz'))
    expect(qobuzCard?.text()).toContain('Connected')
    expect(qobuzCard?.text()).toContain('Add account')

    wrapper.unmount()
  })
})

describe('Salir de Cuentas durante un login (#661)', () => {
  /**
   * Contrato: al desmontar la vista con un intento vivo, la app lo cancela por
   * el wrapper existente de la API; al volver a montar no queda un intento
   * bloqueando el siguiente Connect hasta el timeout del backend.
   */
  it('cancela el intento al desmontar y deja conectar de nuevo al remontar', async () => {
    const state = { accounts: [] as Account[], statuses: disconnectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()
    expect(state.calls.some(call => call.command === 'start_account_login')).toBe(true)

    wrapper.unmount()
    await flushPromises()

    expect(state.calls.find(call => call.command === 'cancel_account_login')?.args)
      .toEqual({ profileKey: 'pk-empty-state' })

    // Al remontar, Connect arranca un intento nuevo en vez de chocar con el viejo.
    const again = await mountAccounts()
    await again.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()
    expect(state.calls.filter(call => call.command === 'start_account_login')).toHaveLength(2)

    // Asienta la espera del segundo intento antes de terminar.
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_CANCELLED, { profile_key: 'pk-empty-state' })
    await flushPromises()
    again.unmount()
  })

  it('cancela el intento si la respuesta del start llega tras el desmontaje', async () => {
    const state = {
      accounts: [] as Account[],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
      startReply: 'deferred' as const,
      resolveStart: undefined as ((reply: LoginStartReply) => void) | undefined,
    }
    installBackend(state)

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()
    expect(state.calls.some(call => call.command === 'start_account_login')).toBe(true)

    // La vista se va antes de que el backend confirme la ventana abierta.
    wrapper.unmount()
    await flushPromises()
    expect(state.calls.some(call => call.command === 'cancel_account_login')).toBe(false)

    state.resolveStart?.({ service: 'qobuz', profile_key: 'pk-late-start' })
    await flushPromises()

    // La respuesta tardía no registra oyentes en una vista muerta: cancela.
    expect(state.calls.find(call => call.command === 'cancel_account_login')?.args)
      .toEqual({ profileKey: 'pk-late-start' })
  })
})

describe('«Cancel» solo mientras el intento está vivo (#565)', () => {
  /**
   * Contrato del issue: «Cancel» solo aparece con un intento vivo; al terminar,
   * la vista vuelve al estado inicial. Un intento puede acabar y emitir su
   * evento ANTES de que la vista tenga sus oyentes puestos: ese evento no se
   * repite, así que la vista pregunta al backend si el intento sigue vivo.
   * Ese intento pudo COMPLETAR (cuenta guardada) o fallar: la vista refresca el
   * estado real y no inventa un desenlace.
   */
  it('un intento que terminó antes de los oyentes refresca el estado sin dejar «Cancel»', async () => {
    const state = {
      accounts: [] as Account[],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
      attemptAlive: false,
      savedOnRefresh: FIRST_ACCOUNT,
    }
    installBackend(state)
    const { toasts } = useToast()
    const toastIdsBefore = new Set(toasts.value.map(toast => toast.id))

    const wrapper = await mountAccounts()
    const accountsReadsBefore = state.calls.filter(call => call.command === 'get_accounts').length
    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()

    // El intento perdido había guardado la cuenta: refrescar la trae a la vista.
    expect(state.calls.filter(call => call.command === 'get_accounts').length)
      .toBeGreaterThan(accountsReadsBefore)
    expect(wrapper.find(`[data-testid="account-row-${FIRST_ACCOUNT.id}"]`).exists()).toBe(true)
    // Sin desenlace conocido no hay toast de éxito ni de error inventado.
    expect(toasts.value.filter(toast => !toastIdsBefore.has(toast.id))).toEqual([])
    expect(wrapper.find('[data-testid="cancel-login-qobuz"]').exists()).toBe(false)
    // La tarjeta vuelve al estado inicial, no se queda en «Connecting…».
    const connect = wrapper.find('[data-testid="connect-service-qobuz"]')
    expect(connect.attributes('disabled')).toBeUndefined()
    expect(connect.text()).toContain('Connect')
    // No hubo nada que cancelar: no se llama al comando.
    expect(state.calls.some(call => call.command === 'cancel_account_login')).toBe(false)
    wrapper.unmount()
  })

  it('pulsar «Cancel» sobre un intento ya terminado no da error y vuelve al estado inicial', async () => {
    const state = {
      accounts: [] as Account[],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
      attemptAlive: true,
    }
    installBackend(state)
    const { toasts } = useToast()
    const errorsBefore = toasts.value.filter(toast => toast.type === 'error').length

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()
    const cancel = wrapper.find('[data-testid="cancel-login-qobuz"]')
    expect(cancel.exists()).toBe(true)

    // El intento terminó entre la última observación y el clic: el backend ya
    // no tiene nada que cancelar.
    state.attemptAlive = false
    await cancel.trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="cancel-login-qobuz"]').exists()).toBe(false)
    expect(toasts.value.filter(toast => toast.type === 'error')).toHaveLength(errorsBefore)
    expect(wrapper.find('[data-testid="connect-service-qobuz"]').attributes('disabled')).toBeUndefined()
    wrapper.unmount()
  })
})

describe('Spotify con la lectura de configuración fallida (#609)', () => {
  /**
   * #609: `get_kv_settings` rechaza (fallo de lectura/conexión). Eso NO
   * prueba que falten credenciales: mostrar «Missing Spotify credentials» con
   * credenciales guardadas y abrir el panel es un engaño. Antes de #597 el
   * clic seguía al backend, que sabe la respuesta real; se conserva.
   */
  function installBackendWithBrokenKvRead(state: {
    accounts: Account[]
    statuses: ServiceStatus[]
    calls: InvokeCall[]
  }) {
    mockInvoke((command, args) => {
      state.calls.push({ command, args })
      if (command === 'get_services') return SERVICES
      if (command === 'get_accounts') return state.accounts
      if (command === 'get_service_statuses') return state.statuses
      if (command === 'get_service_preferences') return []
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_sync_settings') {
        return {
          id: 1,
          auto_sync_enabled: true,
          sync_interval_value: 1,
          sync_interval_unit: 'hours',
          sync_on_startup: true,
          background_download: true,
          max_concurrent_downloads: 3,
          rate_limit_delay_ms: 500,
          pause_on_metered: true,
          pause_on_low_battery: true,
        }
      }
      if (command === 'get_download_settings') return {}
      if (command === 'refresh_account_identities') {
        return { checked: 0, updated: 0, unresolved: 0 }
      }
      if (command === 'get_kv_settings') {
        return Promise.reject(new Error('db locked'))
      }
      if (command === 'start_account_login') {
        return { service: args?.service, profile_key: 'pk-kv-fail' }
      }
      return []
    })
  }

  it('un fallo al leer la configuración no abre el panel ni frena el clic', async () => {
    const state = { accounts: [], statuses: disconnectedStatuses(), calls: [] as InvokeCall[] }
    installBackendWithBrokenKvRead(state)

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-spotify"]').trigger('click')
    await flushPromises()

    // La lectura falló: no hay base para decir «faltan credenciales».
    expect(document.body.querySelector('[data-testid="spotify-api-section"]')).toBeNull()
    // Antes de #597 el clic seguía al backend: se conserva.
    expect(state.calls.find(call => call.command === 'start_account_login')?.args)
      .toEqual({ service: 'spotify' })

    // Cierra el intento para que la promesa no sobreviva al test.
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_CANCELLED, { profile_key: 'pk-kv-fail' })
    await flushPromises()
    wrapper.unmount()
  })
})

describe('Desenlaces del login en Cuentas (#576, #662)', () => {
  it('#576: un fallo de arranque emitido antes de los oyentes se muestra con su motivo', async () => {
    const state = {
      accounts: [] as Account[],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
      attemptAlive: false,
      recordedOutcome: {
        outcome: 'failed',
        payload: { profile_key: 'pk-empty-state', error: 'Failed to create login window' },
      },
    }
    installBackend(state)
    const { toasts } = useToast()
    const toastIdsBefore = new Set(toasts.value.map(toast => toast.id))

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()

    const fresh = toasts.value.filter(toast => !toastIdsBefore.has(toast.id))
    expect(fresh.map(toast => [toast.type, toast.title])).toEqual([
      ['error', 'Failed to connect: Failed to create login window'],
    ])
    expect(state.calls.find(call => call.command === 'account_login_outcome')?.args)
      .toEqual({ profileKey: 'pk-empty-state' })
    expect(wrapper.find('[data-testid="cancel-login-qobuz"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="connect-service-qobuz"]').attributes('disabled')).toBeUndefined()
    wrapper.unmount()
  })

  it('#662: ACCOUNT_LOGIN_FAILED muestra el motivo y devuelve la tarjeta al estado inicial', async () => {
    const state = { accounts: [] as Account[], statuses: disconnectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)
    const { toasts } = useToast()
    const toastIdsBefore = new Set(toasts.value.map(toast => toast.id))

    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="cancel-login-qobuz"]').exists()).toBe(true)

    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_FAILED, {
      profile_key: 'pk-empty-state',
      error: 'Qobuz rejected the token',
    })
    await flushPromises()

    const fresh = toasts.value.filter(toast => !toastIdsBefore.has(toast.id))
    expect(fresh.map(toast => [toast.type, toast.title])).toEqual([
      ['error', 'Failed to connect: Qobuz rejected the token'],
    ])
    expect(wrapper.find('[data-testid="cancel-login-qobuz"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="connect-service-qobuz"]').attributes('disabled')).toBeUndefined()
    wrapper.unmount()
  })

  it('#662: un segundo Connect desde «Add Connection» no pisa el intento en curso', async () => {
    const state = { accounts: [] as Account[], statuses: disconnectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)
    const wrapper = await mountAccounts()

    await wrapper.find('[data-testid="connect-service-qobuz"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="cancel-login-qobuz"]').exists()).toBe(true)

    const addConnection = wrapper.findAll('button').find(button => button.text().includes('Add Connection'))
    await addConnection!.trigger('click')
    await flushPromises()
    const deezer = Array.from(document.body.querySelectorAll<HTMLButtonElement>('.add-connection-wizard button'))
      .find(button => button.textContent?.includes('Deezer'))
    expect(deezer).toBeDefined()
    deezer!.click()
    await flushPromises()

    expect(state.calls.filter(call => call.command === 'start_account_login')).toHaveLength(1)
    // «Working…»/«Cancel» del primer intento siguen a la vista.
    expect(wrapper.find('[data-testid="cancel-login-qobuz"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('#800: Tidal se abre en el navegador del sistema; el campo de pegado y «Finish» aparecen cuando el backend lo ofrece', async () => {
    const state = { accounts: [] as Account[], statuses: disconnectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)
    const wrapper = await mountAccounts()

    await wrapper.find('[data-testid="connect-service-tidal"]').trigger('click')
    await flushPromises()

    // Sin oferta: solo la pista de que Tidal termina solo, nada que copiar ni pegar.
    expect(wrapper.find('[data-testid="login-browser-hint-tidal"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(false)

    // El backend ofrece el pegado de la dirección (sin ventana propia, de inmediato).
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_FALLBACK, { service: 'tidal', profile_key: 'pk-empty-state' })
    await flushPromises()

    const panel = wrapper.find('[data-testid="tidal-login-browser"]')
    expect(panel.exists()).toBe(true)
    expect(wrapper.find('[data-testid="login-browser-hint-tidal"]').exists()).toBe(false)
    expect((wrapper.find('[data-testid="tidal-login-link"]').element as HTMLInputElement).value)
      .toBe('https://login.tidal.com/authorize?client_id=test')

    await wrapper.find('[data-testid="tidal-login-open-browser"]').trigger('click')
    await flushPromises()
    expect(state.calls.find(call => call.command === 'open_tidal_login_in_browser')?.args)
      .toEqual({ profileKey: 'pk-empty-state' })

    const submit = wrapper.find('[data-testid="tidal-login-submit"]')
    expect(submit.attributes('disabled')).toBeDefined()
    const redirect = 'https://tidal.com/android/login/auth?code=abc'
    await wrapper.find('[data-testid="tidal-login-redirect"]').setValue(redirect)
    await submit.trigger('click')
    await flushPromises()
    expect(state.calls.find(call => call.command === 'submit_tidal_login_redirect')?.args)
      .toEqual({ profileKey: 'pk-empty-state', redirectUrl: redirect })

    await wrapper.find('[data-testid="cancel-login-tidal"]').trigger('click')
    await flushPromises()
    expect(state.calls.find(call => call.command === 'cancel_account_login')?.args)
      .toEqual({ profileKey: 'pk-empty-state' })
    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="cancel-login-tidal"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('#800: una oferta que salió antes de escuchar se recupera al preguntar y muestra «Copy» y «Finish»', async () => {
    const state = {
      accounts: [] as Account[],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
      tidalFallbackOffered: true,
    }
    installBackend(state)
    const wrapper = await mountAccounts()

    await wrapper.find('[data-testid="connect-service-tidal"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-copy"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-submit"]').text()).toBe('Finish')
    expect(state.calls.some(call => call.command === 'tidal_login_fallback_offered')).toBe(true)
    // El navegador lo abre el backend con `start_account_login`: la UI no crea ninguna ventana de login.
    expect(state.calls.filter(call => call.command === 'start_account_login')).toHaveLength(1)
    wrapper.unmount()
  })
})

describe('No se pudieron leer las cuentas (#894)', () => {
  const REASON = 'Database error: database disk image is malformed (code 11)'

  it('muestra el motivo completo y Retry, no «No services connected yet»', async () => {
    const state = {
      accounts: [FIRST_ACCOUNT],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
      accountsError: REASON as string | undefined,
    }
    installBackend(state)
    const wrapper = await mountAccounts()

    const notice = wrapper.find('[data-testid="accounts-load-error"]')
    expect(notice.exists()).toBe(true)
    expect(useLiveAnnouncer().assertiveMessage.value).toMatch(/Database error/)
    expect(notice.text()).toContain(REASON)
    resetLiveAnnouncer()
    // Retry y copiar el mensaje completo.
    expect(notice.findAll('button')).toHaveLength(2)
    expect(wrapper.find('[data-testid="accounts-empty-state"]').exists()).toBe(false)
    // «0 / 0» sería un dato inventado.
    expect(wrapper.find('[data-testid="accounts-online-badge"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="accounts-tab-services"]').text()).toBe('Services')

    // Reintentar sin éxito no quita el aviso.
    await wrapper.find('[data-testid="accounts-load-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="accounts-load-error"]').exists()).toBe(true)

    state.accountsError = undefined
    await wrapper.find('[data-testid="accounts-load-retry"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="accounts-load-error"]').exists()).toBe(false)
    expect(wrapper.find(`[data-testid="account-row-${FIRST_ACCOUNT.id}"]`).exists()).toBe(true)
    wrapper.unmount()
  })

  it('si falla al refrescar, avisa y conserva las cuentas ya cargadas', async () => {
    const state = {
      accounts: [FIRST_ACCOUNT],
      statuses: disconnectedStatuses(),
      calls: [] as InvokeCall[],
      accountsError: undefined as string | undefined,
    }
    installBackend(state)
    const wrapper = await mountAccounts()
    expect(wrapper.find('[data-testid="accounts-load-error"]').exists()).toBe(false)

    state.accountsError = REASON
    emitMockEvent(TauriEvents.SYNC_COMPLETE, { service: 'qobuz' })
    await flushPromises()

    expect(wrapper.find('[data-testid="accounts-load-error"]').text()).toContain(REASON)
    expect(wrapper.find(`[data-testid="account-row-${FIRST_ACCOUNT.id}"]`).exists()).toBe(true)
    expect(wrapper.find('[data-testid="accounts-online-badge"]').exists()).toBe(true)
    wrapper.unmount()
  })
})

/**
 * SettingsScrobbling.spec.ts
 *
 * Covers disconnected, connected, 2-step Last.fm OAuth, ListenBrainz token
 * validation, pending queue retry/clear (with confirmation), authPaused inline
 * recovery, and masked-only credential rendering.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import SettingsScrobbling from '@/views/settings/SettingsScrobbling.vue'
import type { ScrobbleStatus } from '@/api/settings'

const openExternalMock = vi.fn().mockResolvedValue(undefined)
vi.mock('@/utils/openExternal', () => ({
  openExternal: (...args: unknown[]) => openExternalMock(...args),
}))

const confirmMock = vi.fn().mockResolvedValue(true)
const toastSuccessMock = vi.fn()
const toastErrorMock = vi.fn()
vi.mock('@/composables/useToast', () => ({
  confirm: (...args: unknown[]) => confirmMock(...args),
  confirmDestructive: (...args: unknown[]) => confirmMock(...args),
  useToast: () => ({
    success: toastSuccessMock,
    error: toastErrorMock,
    info: vi.fn(),
    warning: vi.fn(),
  }),
}))

const RAW_API_KEY = 'lfm_raw_api_key_secret_1234'
const RAW_API_SECRET = 'lfm_raw_api_secret_5678'
const RAW_LB_TOKEN = 'lb_raw_user_token_9999'

function makeStatus(overrides?: {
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

describe('SettingsScrobbling', () => {
  let currentStatus: ScrobbleStatus
  let calls: Array<{ cmd: string; args?: Record<string, unknown> }>

  beforeEach(() => {
    resetMocks()
    openExternalMock.mockClear()
    confirmMock.mockReset().mockResolvedValue(true)
    toastSuccessMock.mockClear()
    toastErrorMock.mockClear()
    calls = []
    currentStatus = makeStatus()

    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      if (cmd === 'get_scrobble_status') return currentStatus
      if (cmd === 'get_lastfm_api_key_status') {
        return {
          configured: currentStatus.lastfm.apiKeyConfigured,
          masked: currentStatus.lastfm.apiKeyMasked,
          source: currentStatus.lastfm.apiKeyConfigured ? 'settings' : 'none',
        }
      }
      if (cmd === 'set_lastfm_api_key') {
        currentStatus = makeStatus({
          lastfm: {
            ...currentStatus.lastfm,
            apiKeyConfigured: true,
            apiKeyMasked: '••••1234',
          },
          listenbrainz: currentStatus.listenbrainz,
        })
        return undefined
      }
      if (cmd === 'set_lastfm_api_secret') {
        currentStatus = makeStatus({
          lastfm: {
            ...currentStatus.lastfm,
            apiSecretConfigured: true,
            apiSecretMasked: '••••5678',
          },
          listenbrainz: currentStatus.listenbrainz,
        })
        return undefined
      }
      if (cmd === 'start_lastfm_auth') {
        return {
          token: 'lfm_req_token_abc',
          authUrl: 'https://www.last.fm/api/auth/?api_key=abc&token=lfm_req_token_abc',
        }
      }
      if (cmd === 'complete_lastfm_auth') {
        currentStatus = makeStatus({
          lastfm: {
            ...currentStatus.lastfm,
            enabled: true,
            sessionConfigured: true,
            username: 'vinyl_lover',
            authPaused: false,
          },
          listenbrainz: currentStatus.listenbrainz,
        })
        return currentStatus
      }
      if (cmd === 'disconnect_lastfm') {
        currentStatus = makeStatus({
          lastfm: {
            ...currentStatus.lastfm,
            enabled: false,
            sessionConfigured: false,
            username: null,
            authPaused: false,
          },
          listenbrainz: currentStatus.listenbrainz,
        })
        return currentStatus
      }
      if (cmd === 'validate_and_save_listenbrainz_token') {
        currentStatus = makeStatus({
          lastfm: currentStatus.lastfm,
          listenbrainz: {
            ...currentStatus.listenbrainz,
            enabled: true,
            tokenConfigured: true,
            tokenMasked: '••••9999',
            username: 'lb_listener',
            authPaused: false,
          },
        })
        return currentStatus
      }
      if (cmd === 'disconnect_listenbrainz') {
        currentStatus = makeStatus({
          lastfm: currentStatus.lastfm,
          listenbrainz: {
            ...currentStatus.listenbrainz,
            enabled: false,
            tokenConfigured: false,
            tokenMasked: null,
            username: null,
            authPaused: false,
          },
        })
        return currentStatus
      }
      if (cmd === 'set_scrobble_enabled') {
        const provider = args?.provider as 'lastfm' | 'listenbrainz'
        const enabled = Boolean(args?.enabled)
        if (provider === 'lastfm') {
          currentStatus = makeStatus({
            lastfm: { ...currentStatus.lastfm, enabled },
            listenbrainz: currentStatus.listenbrainz,
          })
        } else {
          currentStatus = makeStatus({
            lastfm: currentStatus.lastfm,
            listenbrainz: { ...currentStatus.listenbrainz, enabled },
          })
        }
        return currentStatus
      }
      if (cmd === 'retry_scrobble_queue') {
        const provider = args?.provider as 'lastfm' | 'listenbrainz'
        if (provider === 'lastfm') {
          currentStatus = makeStatus({
            lastfm: { ...currentStatus.lastfm, pendingCount: 0 },
            listenbrainz: currentStatus.listenbrainz,
          })
        } else {
          currentStatus = makeStatus({
            lastfm: currentStatus.lastfm,
            listenbrainz: { ...currentStatus.listenbrainz, pendingCount: 0 },
          })
        }
        return currentStatus
      }
      if (cmd === 'clear_scrobble_queue') {
        const provider = args?.provider as 'lastfm' | 'listenbrainz'
        if (provider === 'lastfm') {
          currentStatus = makeStatus({
            lastfm: { ...currentStatus.lastfm, pendingCount: 0 },
            listenbrainz: currentStatus.listenbrainz,
          })
        } else {
          currentStatus = makeStatus({
            lastfm: currentStatus.lastfm,
            listenbrainz: { ...currentStatus.listenbrainz, pendingCount: 0 },
          })
        }
        return currentStatus
      }
      return null
    })
  })

  it('renders disconnected state for both providers without queue controls or auth alerts', async () => {
    const wrapper = mount(SettingsScrobbling)
    await flushPromises()

    expect(wrapper.find('[data-testid="scrobbling-lastfm-card"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="scrobbling-listenbrainz-card"]').exists()).toBe(true)

    expect(wrapper.get('[data-testid="lastfm-enable-toggle"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-testid="listenbrainz-enable-toggle"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-testid="lastfm-connect-btn"]').attributes('disabled')).toBeDefined()

    expect(wrapper.find('[data-testid="lastfm-pending-badge"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="listenbrainz-pending-badge"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="lastfm-auth-paused-banner"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="listenbrainz-auth-paused-banner"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('saves Last.fm credentials masked-only and completes the 2-step OAuth flow', async () => {
    const wrapper = mount(SettingsScrobbling)
    await flushPromises()

    const keyInput = wrapper.get('[data-testid="lastfm-api-key-input"]')
    await keyInput.setValue(RAW_API_KEY)
    await wrapper.get('[data-testid="lastfm-api-key-save"]').trigger('click')
    await flushPromises()

    const secretInput = wrapper.get('[data-testid="lastfm-api-secret-input"]')
    await secretInput.setValue(RAW_API_SECRET)
    await wrapper.get('[data-testid="lastfm-api-secret-save"]').trigger('click')
    await flushPromises()

    expect(wrapper.html()).not.toMatch(new RegExp(RAW_API_KEY))
    expect(wrapper.html()).not.toMatch(new RegExp(RAW_API_SECRET))
    expect(wrapper.get('[data-testid="lastfm-api-key-status"]').text()).toMatch(/••••1234/)
    expect(wrapper.get('[data-testid="lastfm-api-secret-status"]').text()).toMatch(/••••5678/)
    expect((keyInput.element as HTMLInputElement).value).toBe('')
    expect((secretInput.element as HTMLInputElement).value).toBe('')

    // Step 1: start OAuth opens external browser URL and shows confirmation step
    await wrapper.get('[data-testid="lastfm-connect-btn"]').trigger('click')
    await flushPromises()

    expect(openExternalMock).toHaveBeenCalledWith(
      'https://www.last.fm/api/auth/?api_key=abc&token=lfm_req_token_abc',
    )
    expect(wrapper.find('[data-testid="lastfm-auth-confirm"]').exists()).toBe(true)

    // Step 2: complete OAuth updates username and enables scrobbling
    await wrapper.get('[data-testid="lastfm-complete-auth-btn"]').trigger('click')
    await flushPromises()

    expect(calls.find(c => c.cmd === 'complete_lastfm_auth')?.args).toEqual({
      token: 'lfm_req_token_abc',
    })
    expect(wrapper.get('[data-testid="lastfm-connection-badge"]').text()).toMatch(/@vinyl_lover/)
    expect(wrapper.get('[data-testid="lastfm-enable-toggle"]').attributes('aria-checked')).toBe('true')
    expect(wrapper.find('[data-testid="lastfm-auth-confirm"]').exists()).toBe(false)

    // Toggle off & disconnect
    await wrapper.get('[data-testid="lastfm-enable-toggle"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-testid="lastfm-enable-toggle"]').attributes('aria-checked')).toBe('false')

    await wrapper.get('[data-testid="lastfm-disconnect-btn"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="lastfm-disconnect-btn"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('validates and saves ListenBrainz token masked-only, toggles, and disconnects', async () => {
    const wrapper = mount(SettingsScrobbling)
    await flushPromises()

    const tokenInput = wrapper.get('[data-testid="listenbrainz-token-input"]')
    await tokenInput.setValue(RAW_LB_TOKEN)
    await wrapper.get('[data-testid="listenbrainz-connect-btn"]').trigger('click')
    await flushPromises()

    expect(calls.find(c => c.cmd === 'validate_and_save_listenbrainz_token')?.args).toEqual({
      token: RAW_LB_TOKEN,
    })
    expect(wrapper.html()).not.toMatch(new RegExp(RAW_LB_TOKEN))
    expect((tokenInput.element as HTMLInputElement).value).toBe('')
    expect(wrapper.get('[data-testid="listenbrainz-token-status"]').text()).toMatch(/••••9999/)
    expect(wrapper.get('[data-testid="listenbrainz-connection-badge"]').text()).toMatch(/@lb_listener/)
    expect(wrapper.get('[data-testid="listenbrainz-enable-toggle"]').attributes('aria-checked')).toBe('true')

    await wrapper.get('[data-testid="listenbrainz-disconnect-btn"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="listenbrainz-disconnect-btn"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('shows pending queue controls, retries queue, and requires confirmation before clearing', async () => {
    currentStatus = makeStatus({
      lastfm: {
        enabled: true,
        apiKeyConfigured: true,
        apiKeyMasked: '••••1234',
        apiSecretConfigured: true,
        apiSecretMasked: '••••5678',
        sessionConfigured: true,
        username: 'vinyl_lover',
        pendingCount: 3,
      },
      listenbrainz: {
        enabled: true,
        tokenConfigured: true,
        tokenMasked: '••••9999',
        username: 'lb_listener',
        pendingCount: 2,
      },
    })

    const wrapper = mount(SettingsScrobbling)
    await flushPromises()

    expect(wrapper.get('[data-testid="lastfm-pending-badge"]').text()).toMatch(/3/)
    expect(wrapper.get('[data-testid="listenbrainz-pending-badge"]').text()).toMatch(/2/)

    // Retry Last.fm queue flushes and hides badge/controls
    await wrapper.get('[data-testid="lastfm-retry-queue-btn"]').trigger('click')
    await flushPromises()

    expect(calls.find(c => c.cmd === 'retry_scrobble_queue')?.args).toEqual({ provider: 'lastfm' })
    expect(wrapper.find('[data-testid="lastfm-pending-badge"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="lastfm-queue-controls"]').exists()).toBe(false)

    // Cancel confirmation on ListenBrainz Clear Queue does not invoke backend
    confirmMock.mockResolvedValueOnce(false)
    await wrapper.get('[data-testid="listenbrainz-clear-queue-btn"]').trigger('click')
    await flushPromises()
    expect(calls.some(c => c.cmd === 'clear_scrobble_queue')).toBe(false)
    expect(wrapper.find('[data-testid="listenbrainz-pending-badge"]').exists()).toBe(true)

    // Accept confirmation clears ListenBrainz queue
    confirmMock.mockResolvedValueOnce(true)
    await wrapper.get('[data-testid="listenbrainz-clear-queue-btn"]').trigger('click')
    await flushPromises()
    expect(calls.find(c => c.cmd === 'clear_scrobble_queue')?.args).toEqual({
      provider: 'listenbrainz',
    })
    expect(wrapper.find('[data-testid="listenbrainz-pending-badge"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('renders inline authPaused alerts with Reconnect actions for both providers', async () => {
    currentStatus = makeStatus({
      lastfm: {
        enabled: true,
        apiKeyConfigured: true,
        apiKeyMasked: '••••1234',
        apiSecretConfigured: true,
        apiSecretMasked: '••••5678',
        sessionConfigured: true,
        username: 'vinyl_lover',
        authPaused: true,
        pendingCount: 4,
      },
      listenbrainz: {
        enabled: true,
        tokenConfigured: true,
        tokenMasked: '••••9999',
        username: 'lb_listener',
        authPaused: true,
        pendingCount: 1,
      },
    })

    const wrapper = mount(SettingsScrobbling, { attachTo: document.body })
    await flushPromises()

    const lfmBanner = wrapper.get('[data-testid="lastfm-auth-paused-banner"]')
    const lbBanner = wrapper.get('[data-testid="listenbrainz-auth-paused-banner"]')
    expect(lfmBanner.attributes('role')).toBe('alert')
    expect(lbBanner.attributes('role')).toBe('alert')

    // Retry Now is disabled while auth is paused
    expect(wrapper.get('[data-testid="lastfm-retry-queue-btn"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-testid="listenbrainz-retry-queue-btn"]').attributes('disabled')).toBeDefined()

    // Last.fm Reconnect kicks off OAuth flow
    await wrapper.get('[data-testid="lastfm-reconnect-btn"]').trigger('click')
    await flushPromises()
    expect(calls.some(c => c.cmd === 'start_lastfm_auth')).toBe(true)
    expect(wrapper.find('[data-testid="lastfm-auth-confirm"]').exists()).toBe(true)

    // ListenBrainz Reconnect focuses token input
    await wrapper.get('[data-testid="listenbrainz-reconnect-btn"]').trigger('click')
    expect(document.activeElement).toBe(wrapper.get('[data-testid="listenbrainz-token-input"]').element)

    wrapper.unmount()
  })
})

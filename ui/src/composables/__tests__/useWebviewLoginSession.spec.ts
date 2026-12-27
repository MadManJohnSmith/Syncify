import { defineComponent } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { listen } from '@tauri-apps/api/event'
import { mockInvoke, resetMocks, emitMockEvent } from '@/__tests__/setup'
import { TauriEvents } from '@/api/tauri'
import {
  safeAuthError,
  useWebviewLoginSession,
  type UseWebviewLoginSessionOptions,
} from '../useWebviewLoginSession'

interface InvokeCall {
  command: string
  args?: Record<string, unknown>
}

function mountSession(options?: UseWebviewLoginSessionOptions) {
  let api!: ReturnType<typeof useWebviewLoginSession>
  const Host = defineComponent({
    setup() {
      api = useWebviewLoginSession(options)
      return () => null
    },
  })
  const wrapper = mount(Host)
  return { wrapper, api }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

describe('safeAuthError', () => {
  it('redacts HTTP and HTTPS URLs', () => {
    const out = safeAuthError(
      new Error('Redirect failed at https://accounts.spotify.com/authorize?code=secret123 and http://localhost:8888/cb'),
    )
    expect(out).toBe('Redirect failed at [URL hidden] and [URL hidden]')
  })

  it('redacts Bearer and known credential token patterns', () => {
    const raw =
      'Auth failed: Bearer eyJhbGciOi.secret sp_dc=cookie123 sp_key:key456 access_token=tok789 refresh_token=ref000 client_secret:sec999'
    const out = safeAuthError(raw)
    expect(out).toBe(
      'Auth failed: [credential hidden] [credential hidden] [credential hidden] [credential hidden] [credential hidden] [credential hidden]',
    )
  })

  it('trims output to 300 characters and handles unknown error values', () => {
    expect(safeAuthError('a'.repeat(400))).toHaveLength(300)
    expect(safeAuthError({ unexpected: true })).toBe('Unknown authentication error')
    expect(safeAuthError(null)).toBe('Unknown authentication error')
  })
})

describe('useWebviewLoginSession', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('completes a new-account login, tracks active state, ignores mismatched profile keys, and clears state', async () => {
    const calls: InvokeCall[] = []
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'start_account_login') {
        return { service: 'qobuz', profile_key: 'pk-1' }
      }
      if (command === 'account_login_active') return true
      return null
    })

    const { wrapper, api } = mountSession()
    const promise = api.startLogin('qobuz')
    await flushPromises()

    expect(api.activeLogin.value).toEqual({ service: 'qobuz', profileKey: 'pk-1' })
    expect(api.activeProfileKey.value).toBe('pk-1')

    // Event for another profile key must be ignored
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, {
      profile_key: 'pk-other',
      account_id: 999,
    })
    await flushPromises()
    expect(api.activeProfileKey.value).toBe('pk-1')

    // Event for this attempt settles the session
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, {
      profile_key: 'pk-1',
      account_id: 42,
      account_outcome: 'added',
    })
    const result = await promise
    expect(result).toEqual({
      outcome: 'completed',
      payload: { profile_key: 'pk-1', account_id: 42, account_outcome: 'added' },
    })
    expect(api.activeLogin.value).toBeNull()
    expect(api.activeProfileKey.value).toBeNull()
    expect(calls.find(c => c.command === 'start_account_login')?.args).toEqual({ service: 'qobuz' })
    wrapper.unmount()
  })

  it('supports reauthenticateAccount flow', async () => {
    const calls: InvokeCall[] = []
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'reauthenticate_account') {
        return { service: 'spotify', profile_key: 'pk-reauth', account_id: 7 }
      }
      if (command === 'account_login_active') return true
      return null
    })

    const { wrapper, api } = mountSession()
    const promise = api.reauthenticate(7, 'spotify')
    await flushPromises()

    expect(api.activeLogin.value).toEqual({ service: 'spotify', profileKey: 'pk-reauth' })
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, {
      profile_key: 'pk-reauth',
      account_id: 7,
      account_outcome: 'reconnected',
    })

    const result = await promise
    expect(result.outcome).toBe('completed')
    expect(result.payload.account_outcome).toBe('reconnected')
    expect(calls.find(c => c.command === 'reauthenticate_account')?.args).toEqual({ accountId: 7 })
    wrapper.unmount()
  })

  it('resolves failed and cancelled events', async () => {
    mockInvoke((command) => {
      if (command === 'start_account_login') return { service: 'tidal', profile_key: 'pk-fail' }
      if (command === 'account_login_active') return true
      return null
    })

    const { wrapper, api } = mountSession()
    const failPromise = api.startLogin('tidal')
    await flushPromises()
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_FAILED, {
      profile_key: 'pk-fail',
      error: 'Bad credentials',
    })
    expect(await failPromise).toEqual({
      outcome: 'failed',
      payload: { profile_key: 'pk-fail', error: 'Bad credentials' },
    })

    const cancelPromise = api.startLogin('tidal')
    await flushPromises()
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_CANCELLED, { profile_key: 'pk-fail' })
    expect(await cancelPromise).toEqual({
      outcome: 'cancelled',
      payload: { profile_key: 'pk-fail' },
    })
    wrapper.unmount()
  })

  it('detaches listeners that resolve after the session has already settled', async () => {
    const listenMock = vi.mocked(listen)
    const lateUnlisten = vi.fn()
    const lateListenDeferred = deferred<() => void>()
    const originalImpl = listenMock.getMockImplementation()

    listenMock.mockImplementation((eventName, handler) => {
      if (eventName === TauriEvents.ACCOUNT_LOGIN_CANCELLED) {
        return lateListenDeferred.promise
      }
      return originalImpl!(eventName, handler)
    })

    try {
      mockInvoke((command) => {
        if (command === 'start_account_login') return { service: 'qobuz', profile_key: 'pk-late' }
        if (command === 'account_login_active') return true
        return null
      })

      const { wrapper, api } = mountSession()
      const promise = api.startLogin('qobuz')
      await flushPromises()

      // Complete before the third listen() resolves
      emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, { profile_key: 'pk-late' })
      expect((await promise).outcome).toBe('completed')

      // Now the late listen() resolves and must immediately unlisten
      lateListenDeferred.resolve(lateUnlisten)
      await flushPromises()
      expect(lateUnlisten).toHaveBeenCalledTimes(1)
      wrapper.unmount()
    } finally {
      if (originalImpl) listenMock.mockImplementation(originalImpl)
    }
  })

  it.each([
    ['completed', { profile_key: 'pk-rec', account_id: 11 }],
    ['failed', { profile_key: 'pk-rec', error: 'Window failed to open' }],
    ['cancelled', { profile_key: 'pk-rec' }],
  ] as const)(
    'recovers lost %s event through isAccountLoginActive + getAccountLoginOutcome',
    async (recordedOutcome, recordedPayload) => {
      mockInvoke((command) => {
        if (command === 'start_account_login') return { service: 'qobuz', profile_key: 'pk-rec' }
        if (command === 'account_login_active') return false
        if (command === 'account_login_outcome') {
          return { outcome: recordedOutcome, payload: recordedPayload }
        }
        return null
      })

      const { wrapper, api } = mountSession()
      const result = await api.startLogin('qobuz')
      expect(result).toEqual({ outcome: recordedOutcome, payload: recordedPayload })
      expect(api.activeLogin.value).toBeNull()
      wrapper.unmount()
    },
  )

  it('returns gone when the attempt is inactive and no recorded outcome exists', async () => {
    mockInvoke((command) => {
      if (command === 'start_account_login') return { service: 'qobuz', profile_key: 'pk-gone' }
      if (command === 'account_login_active') return false
      if (command === 'account_login_outcome') return null
      return null
    })

    const { wrapper, api } = mountSession()
    const result = await api.startLogin('qobuz')
    expect(result).toEqual({ outcome: 'gone', payload: { profile_key: 'pk-gone' } })
    expect(api.activeLogin.value).toBeNull()
    wrapper.unmount()
  })

  it('enforces single-flight cancellation and forwards redacted errors to onCancelError', async () => {
    const cancelGate = deferred<{ cancelled: boolean; profile_key: string }>()
    const calls: InvokeCall[] = []
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'start_account_login') return { service: 'qobuz', profile_key: 'pk-cancel' }
      if (command === 'account_login_active') return true
      if (command === 'cancel_account_login') return cancelGate.promise
      return null
    })

    const onCancelError = vi.fn()
    const { wrapper, api } = mountSession({ onCancelError })
    const loginPromise = api.startLogin('qobuz')
    await flushPromises()

    // Concurrent cancel() calls must only issue one backend IPC call
    const firstCancel = api.cancel()
    const secondCancel = api.cancel()
    expect(calls.filter(c => c.command === 'cancel_account_login')).toHaveLength(1)

    cancelGate.resolve({ cancelled: true, profile_key: 'pk-cancel' })
    await Promise.all([firstCancel, secondCancel])
    expect((await loginPromise).outcome).toBe('cancelled')
    expect(api.activeLogin.value).toBeNull()

    // Error path: invokes onCancelError with redacted message
    mockInvoke((command) => {
      if (command === 'start_account_login') return { service: 'qobuz', profile_key: 'pk-err' }
      if (command === 'account_login_active') return true
      if (command === 'cancel_account_login') {
        return Promise.reject(new Error('Failed at https://secret.example/cb with Bearer tok123'))
      }
      return null
    })

    const loginPromise2 = api.startLogin('qobuz')
    await flushPromises()
    await api.cancel()
    expect(onCancelError).toHaveBeenCalledTimes(1)
    expect(onCancelError.mock.calls[0][1]).toBe('Failed at [URL hidden] with [credential hidden]')

    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_CANCELLED, { profile_key: 'pk-err' })
    await loginPromise2
    wrapper.unmount()
  })

  it('cancels an active login automatically on component unmount', async () => {
    const calls: InvokeCall[] = []
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'start_account_login') return { service: 'tidal', profile_key: 'pk-unmount' }
      if (command === 'account_login_active') return true
      if (command === 'cancel_account_login') return { cancelled: true, profile_key: 'pk-unmount' }
      return null
    })

    const { wrapper, api } = mountSession()
    const loginPromise = api.startLogin('tidal')
    await flushPromises()

    wrapper.unmount()
    await flushPromises()

    expect(calls.find(c => c.command === 'cancel_account_login')?.args).toEqual({
      profileKey: 'pk-unmount',
    })
    expect((await loginPromise).outcome).toBe('cancelled')
  })

  it('cancels a login whose startAccountLogin resolves after unmount without installing listeners', async () => {
    const startGate = deferred<{ service: string; profile_key: string }>()
    const calls: InvokeCall[] = []
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'start_account_login') return startGate.promise
      if (command === 'cancel_account_login') return { cancelled: true, profile_key: 'pk-post-unmount' }
      return null
    })

    const { wrapper, api } = mountSession()
    const loginPromise = api.startLogin('qobuz')

    // Unmount before startAccountLogin resolves
    wrapper.unmount()
    startGate.resolve({ service: 'qobuz', profile_key: 'pk-post-unmount' })
    const result = await loginPromise

    expect(result).toEqual({ outcome: 'cancelled', payload: { profile_key: 'pk-post-unmount' } })
    expect(calls.find(c => c.command === 'cancel_account_login')?.args).toEqual({
      profileKey: 'pk-post-unmount',
    })
    expect(vi.mocked(listen)).not.toHaveBeenCalled()
  })
})

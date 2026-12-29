/**
 * Unit tests for useLogs secret redaction and sessionStorage hardening (TASK-101 / SEC-017)
 */

import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import {
  useLogs,
  resetLogs,
  flushPendingLogs,
  redactSecretString,
  redactSensitiveData,
  redactLogEntry,
  persistToSessionStorage,
  SESSION_STORAGE_KEY,
  PERSIST_DEBOUNCE_MS,
  type LogEntry
} from '../useLogs'

describe('useLogs Secret Redaction & SessionStorage Hardening (SEC-017)', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    sessionStorage.clear()
    resetLogs()
  })

  afterEach(() => {
    vi.restoreAllMocks()
    vi.useRealTimers()
  })

  describe('redactSecretString', () => {

    it('redacts basic authentication credentials', () => {
      const input = 'Authorization: Basic dXNlcjpwYXNzd29yZDEyMw=='
      const output = redactSecretString(input)
      expect(output).not.toContain('dXNlcjpwYXNzd29yZDEyMw==')
      expect(output).toContain('Basic [REDACTED]')
    })

    const jwt = 'eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c'

    it.each([
      {
        name: 'query',
        input: 'GET /search?api_key=AIzaSySecretApiKey123&query=jazz',
        check: (output: string) => {
          expect(output).toBe('GET /search?api_key=[REDACTED]&query=jazz')
        },
      },
      {
        name: 'key-value password',
        input: 'Connection failed with password="my_super_secret_pwd" for user admin',
        check: (output: string) => {
          expect(output).toBe('Connection failed with password="[REDACTED]" for user admin')
        },
      },
      {
        name: 'key-value token',
        input: 'token: secret-token-xyz-888',
        check: (output: string) => {
          expect(output).toBe('token: [REDACTED]')
        },
      },
      {
        name: 'cookie header',
        input: 'Headers: Cookie: session_id=session_val_12345; user=john',
        check: (output: string) => {
          expect(output).toBe('Headers: Cookie: [REDACTED]')
        },
      },
      {
        name: 'JWT',
        input: `User payload with jwt=${jwt}`,
        check: (output: string) => {
          expect(output).not.toContain(jwt)
          expect(output).toContain('[REDACTED')
        },
      },
    ])('redacts query and key-value secrets (api_key, token, password, secret, cookie): $name', ({ input, check }) => {
      check(redactSecretString(input))
    })
  })

  describe('redactSensitiveData', () => {
    it.each([
      {
        name: 'claves de objeto anidadas',
        run: () => {
          const details = {
            endpoint: '/api/v1/auth',
            token: 'secret_token_123',
            apiKey: 'secret_key_456',
            password: 'cleartext_password',
            client_secret: 'oauth_secret_789',
            nested: {
              access_token: 'nested_secret_token',
              safeField: 'normal value'
            }
          }

          const redacted = redactSensitiveData(details)
          expect(redacted.token).toBe('[REDACTED]')
          expect(redacted.apiKey).toBe('[REDACTED]')
          expect(redacted.password).toBe('[REDACTED]')
          expect(redacted.client_secret).toBe('[REDACTED]')
          expect(redacted.nested.access_token).toBe('[REDACTED]')
          expect(redacted.nested.safeField).toBe('normal value')
          expect(redacted.endpoint).toBe('/api/v1/auth')
        },
      },
      {
        name: 'arrays y referencias circulares',
        run: () => {
          const circularObj: any = { name: 'circular test' }
          circularObj.self = circularObj

          const result = redactSensitiveData(circularObj)
          expect(result.self).toBe('[CIRCULAR]')

          const arrayData = [
            { token: 'token1' },
            { message: 'Authorization: Bearer tok2' }
          ]
          const arrayResult = redactSensitiveData(arrayData)
          expect(arrayResult[0].token).toBe('[REDACTED]')
          expect(arrayResult[1].message).toContain('Bearer [REDACTED]')
        },
      },
    ])('redacts sensitive object keys in details: $name', ({ run }) => {
      run()
    })
  })

  describe('SessionStorage Persistence Hardening', () => {
    it('redacts secrets before persisting to sessionStorage via persistToSessionStorage', () => {
      const entries: LogEntry[] = [
        {
          id: 'log-1',
          time: '12:00:00',
          level: 'error',
          provider: 'Spotify',
          category: 'Auth',
          message: 'Token expired: Bearer spotify_secret_access_token_123',
          rawCategory: 'security',
          details: {
            apiKey: 'spotify_api_key_456',
            token: 'refresh_tok_789',
            url: 'https://user:password123@api.spotify.com'
          }
        }
      ]

      persistToSessionStorage(entries, true)

      const storedRaw = sessionStorage.getItem(SESSION_STORAGE_KEY)
      expect(storedRaw).not.toBeNull()
      expect(storedRaw).not.toContain('spotify_secret_access_token_123')
      expect(storedRaw).not.toContain('spotify_api_key_456')
      expect(storedRaw).not.toContain('refresh_tok_789')
      expect(storedRaw).not.toContain('password123')

      const parsed = JSON.parse(storedRaw!)
      expect(parsed[0].message).toBe('Token expired: Bearer [REDACTED]')
      expect(parsed[0].details.apiKey).toBe('[REDACTED]')
      expect(parsed[0].details.token).toBe('[REDACTED]')
      expect(parsed[0].details.url).toContain('[REDACTED]')
    })

    it('redacts secrets when logs are added via useLogs().addLog and debounced to sessionStorage', () => {
      const { addLog } = useLogs()

      addLog({
        level: 'warn',
        provider: 'Tidal',
        category: 'Download',
        message: 'Download error with api_key=tidal_super_secret_key_888 and Bearer tidal_bearer_abc',
        rawCategory: 'downloads',
        details: {
          cookie: 'session_cookie=sensitive_session_val',
          userPassword: 'plaintext_password'
        }
      })

      // Before frame flush and trailing debounce advance, nothing is persisted yet
      expect(sessionStorage.getItem(SESSION_STORAGE_KEY)).toBeNull()

      // Still not persisted at 60ms (old 50ms throttle is replaced by 750ms trailing debounce)
      vi.advanceTimersByTime(60)
      expect(sessionStorage.getItem(SESSION_STORAGE_KEY)).toBeNull()

      // Advance past trailing debounce + idle callback fallback
      vi.advanceTimersByTime(PERSIST_DEBOUNCE_MS + 50)

      const storedRaw = sessionStorage.getItem(SESSION_STORAGE_KEY)
      expect(storedRaw).not.toBeNull()
      expect(storedRaw).not.toContain('tidal_super_secret_key_888')
      expect(storedRaw).not.toContain('tidal_bearer_abc')
      expect(storedRaw).not.toContain('sensitive_session_val')
      expect(storedRaw).not.toContain('plaintext_password')

      const parsed = JSON.parse(storedRaw!)
      expect(parsed[0].message).toContain('api_key=[REDACTED]')
      expect(parsed[0].message).toContain('Bearer [REDACTED]')
      expect(parsed[0].details.cookie).toBe('[REDACTED]')
    })

    it('fires persistToSessionStorage once after burst activity settles and redacts all secrets', () => {
      const { addLog } = useLogs()
      const setItemSpy = vi.spyOn(Storage.prototype, 'setItem')

      // Simulate an active burst of logs arriving every 100ms over 1 second
      for (let burst = 0; burst < 10; burst++) {
        for (let i = 0; i < 20; i++) {
          addLog({
            level: 'info',
            provider: 'Qobuz',
            category: 'Downloads',
            message: `Burst ${burst}-${i} token=secret_burst_${burst}_${i}`,
            rawCategory: 'downloads',
            details: {
              apiKey: `api_key_secret_${burst}_${i}`,
              safeIndex: i,
            },
          })
        }
        // Flush the frame batch
        vi.advanceTimersByTime(100)
        // Trailing debounce keeps resetting during active burst: zero writes so far
        expect(setItemSpy).not.toHaveBeenCalled()
      }

      // Still no writes right before the trailing debounce elapses
      vi.advanceTimersByTime(PERSIST_DEBOUNCE_MS - 150)
      expect(setItemSpy).not.toHaveBeenCalled()

      // Once burst settles past trailing debounce + idle scheduling, writes exactly once
      vi.advanceTimersByTime(250)
      expect(setItemSpy).toHaveBeenCalledTimes(1)

      const storedRaw = sessionStorage.getItem(SESSION_STORAGE_KEY)
      expect(storedRaw).not.toBeNull()
      expect(storedRaw).not.toContain('secret_burst_')
      expect(storedRaw).not.toContain('api_key_secret_')

      const parsed = JSON.parse(storedRaw!)
      expect(parsed).toHaveLength(200)
      expect(parsed[0].message).toContain('token=[REDACTED]')
      expect(parsed[0].details.apiKey).toBe('[REDACTED]')
    })

    it('uses requestIdleCallback when available and supports immediate persistence on page unload', async () => {
      const idleCallbacks: Array<() => void> = []
      const mockRic = vi.fn((cb: IdleRequestCallback) => {
        idleCallbacks.push(() => cb({ didTimeout: false, timeRemaining: () => 50 }))
        return idleCallbacks.length
      })
      const mockCic = vi.fn()
      const origRic = window.requestIdleCallback
      const origCic = window.cancelIdleCallback
      window.requestIdleCallback = mockRic
      window.cancelIdleCallback = mockCic

      try {
        const { addLog, initLogListeners } = useLogs()
        await initLogListeners()
        const setItemSpy = vi.spyOn(Storage.prototype, 'setItem')

        addLog({
          level: 'warn',
          provider: 'Spotify',
          category: 'Auth',
          message: 'Bearer secret_idle_token_999',
          rawCategory: 'security',
        })
        flushPendingLogs()

        vi.advanceTimersByTime(PERSIST_DEBOUNCE_MS)
        expect(mockRic).toHaveBeenCalledTimes(1)
        expect(setItemSpy).not.toHaveBeenCalled()

        // Fire idle callback -> writes redacted entry
        idleCallbacks[0]()
        expect(setItemSpy).toHaveBeenCalledTimes(1)
        expect(sessionStorage.getItem(SESSION_STORAGE_KEY)).not.toContain('secret_idle_token_999')

        // Queue another entry and fire beforeunload before debounce expires -> immediate flush + persist
        setItemSpy.mockClear()
        addLog({
          level: 'error',
          provider: 'Tidal',
          category: 'Auth',
          message: 'password="unload_secret_value"',
          rawCategory: 'security',
        })
        window.dispatchEvent(new Event('beforeunload'))
        expect(setItemSpy).toHaveBeenCalledTimes(1)
        const afterUnload = sessionStorage.getItem(SESSION_STORAGE_KEY)!
        expect(afterUnload).not.toContain('unload_secret_value')
        const parsedUnload = JSON.parse(afterUnload)
        expect(parsedUnload[0].message).toBe('password="[REDACTED]"')
      } finally {
        window.requestIdleCallback = origRic
        window.cancelIdleCallback = origCic
      }
    })
  })
})

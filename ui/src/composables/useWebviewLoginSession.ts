import { computed, getCurrentInstance, onBeforeUnmount, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { accountsApi, type AccountLoginStart } from '@/api/accounts'
import { TauriEvents } from '@/api/tauri'

/**
 * Desenlace del intento de login en WebView.
 * `gone`: terminó antes de que la vista tuviera sus oyentes puestos y el
 * backend no conservó un desenlace conocido (#565/#576).
 */
export type AccountLoginOutcome = 'completed' | 'failed' | 'cancelled' | 'gone'

export interface AccountLoginPayload {
  profile_key?: string
  account_id?: number
  /** `reconnected`: the login matched an existing account and refreshed it;
   *  `added`: a different user of the service, saved as a new account. */
  account_outcome?: 'reconnected' | 'added'
  /** Identity that matched an existing account (ADR-0007, decision 13). */
  matched_by?: 'external_user_id' | 'email' | 'no_identity' | 'selected_account' | null
  /** `false` when the provider did not say which user signed in. */
  identified?: boolean
  display_name?: string
  error?: string | null
}

export interface AccountLoginResult {
  outcome: AccountLoginOutcome
  payload: AccountLoginPayload
}

export interface ActiveWebviewLogin {
  service: string
  profileKey: string
}

export interface UseWebviewLoginSessionOptions {
  /**
   * Optional error handler invoked when `cancel()` fails.
   * When omitted, `cancel()` rethrows the underlying error.
   */
  onCancelError?: (error: unknown, safeMessage: string) => void
}

const KNOWN_RECORDED_OUTCOMES: ReadonlySet<string> = new Set([
  'completed',
  'failed',
  'cancelled',
])

/**
 * Preserve the actual IPC error message, but never render tokens, URLs with
 * query parameters, or credential-bearing provider responses in a toast/banner.
 */
export function safeAuthError(error: unknown): string {
  const message =
    error instanceof Error
      ? error.message
      : typeof error === 'string'
        ? error
        : 'Unknown authentication error'
  return message
    .replace(/https?:\/\/\S+/gi, '[URL hidden]')
    .replace(
      /\b(?:Bearer\s+|sp_dc\s*[=:]\s*|sp_key\s*[=:]\s*|access_token\s*[=:]\s*|refresh_token\s*[=:]\s*|client_secret\s*[=:]\s*)\S+/gi,
      '[credential hidden]',
    )
    .slice(0, 300)
}

/**
 * Shared Vue composable for in-app Tauri WebView login sessions (#84).
 *
 * Manages reactive active login state, Tauri event listeners with late-listen
 * settlement guards, lost-event recovery (#565/#576), single-flight
 * cancellation, and automatic unmount/post-unmount cleanup (#661).
 */
export function useWebviewLoginSession(options: UseWebviewLoginSessionOptions = {}) {
  const activeLogin = ref<ActiveWebviewLogin | null>(null)
  const activeProfileKey = computed(() => activeLogin.value?.profileKey ?? null)

  let unlisteners: UnlistenFn[] = []
  let cancelInFlight = false
  let pendingWaitCancel: (() => void) | null = null
  let disposed = false

  function unlistenAll() {
    unlisteners.forEach(unlisten => unlisten())
    unlisteners = []
  }

  function settlePendingWait() {
    pendingWaitCancel?.()
    pendingWaitCancel = null
  }

  function awaitOutcome(profileKey: string, service: string): Promise<AccountLoginResult> {
    activeLogin.value = { service, profileKey }
    return new Promise((resolve, reject) => {
      let settled = false
      const release = () => {
        settled = true
        pendingWaitCancel = null
        if (activeLogin.value?.profileKey === profileKey) {
          activeLogin.value = null
        }
        unlistenAll()
      }
      const finish = (outcome: AccountLoginOutcome, payload: AccountLoginPayload = {}) => {
        if (settled) return
        release()
        resolve({ outcome, payload })
      }
      pendingWaitCancel = () => finish('cancelled', { profile_key: profileKey })

      const onEvent = (outcome: AccountLoginOutcome) => (event: { payload?: AccountLoginPayload }) => {
        const payload = event?.payload ?? {}
        // One live attempt at a time by backend design: filter by profile_key when present.
        if (payload.profile_key && payload.profile_key !== profileKey) return
        finish(outcome, payload)
      }

      const register = (outcome: AccountLoginOutcome, event: string) =>
        listen<AccountLoginPayload>(event, onEvent(outcome)).then(unlisten => {
          // The attempt may have already settled while `listen()` was resolving.
          if (settled) unlisten()
          else unlisteners.push(unlisten)
        })

      // #565/#576: the attempt can finish and emit its terminal event before
      // these listeners exist. Once all listeners are installed, check whether
      // the attempt is still active; if not, query its recorded outcome.
      void Promise.all([
        register('completed', TauriEvents.ACCOUNT_LOGIN_COMPLETED),
        register('failed', TauriEvents.ACCOUNT_LOGIN_FAILED),
        register('cancelled', TauriEvents.ACCOUNT_LOGIN_CANCELLED),
      ])
        .then(async () => {
          if (settled) return
          const alive = await accountsApi.isAccountLoginActive(profileKey).catch(() => true)
          if (settled || alive !== false) return
          const recorded = await accountsApi.getAccountLoginOutcome(profileKey).catch(() => null)
          if (recorded && KNOWN_RECORDED_OUTCOMES.has(recorded.outcome)) {
            finish(recorded.outcome, recorded.payload as AccountLoginPayload)
          } else {
            finish('gone', { profile_key: profileKey })
          }
        })
        .catch((err: unknown) => {
          if (settled) return
          release()
          void accountsApi.cancelAccountLogin(profileKey).catch(() => {})
          reject(err)
        })
    })
  }

  async function runAttempt(
    start: () => Promise<AccountLoginStart>,
    fallbackService: string,
  ): Promise<AccountLoginResult> {
    if (disposed) {
      return { outcome: 'cancelled', payload: {} }
    }
    const started = await start()
    if (disposed) {
      await accountsApi.cancelAccountLogin(started.profile_key).catch(() => {})
      return { outcome: 'cancelled', payload: { profile_key: started.profile_key } }
    }
    return awaitOutcome(started.profile_key, started.service || fallbackService)
  }

  async function startLogin(service: string): Promise<AccountLoginResult> {
    return runAttempt(() => accountsApi.startAccountLogin(service), service)
  }

  async function reauthenticate(
    accountId: number,
    fallbackService = '',
  ): Promise<AccountLoginResult> {
    return runAttempt(() => accountsApi.reauthenticateAccount(accountId), fallbackService)
  }

  async function cancel(): Promise<void> {
    const attempt = activeLogin.value
    if (!attempt || cancelInFlight) return
    cancelInFlight = true
    try {
      await accountsApi.cancelAccountLogin(attempt.profileKey)
      // Cancelling an attempt that already finished responds `cancelled: false`
      // and is not an error (#565). Reset local state immediately without
      // waiting for an event that may have already been lost.
      settlePendingWait()
    } catch (err) {
      if (options.onCancelError) {
        options.onCancelError(err, safeAuthError(err))
      } else {
        throw err
      }
    } finally {
      cancelInFlight = false
    }
  }

  function dispose() {
    disposed = true
    const attempt = activeLogin.value
    if (attempt) {
      // Leaving the view cancels the active login so no orphan session blocks
      // the next Connect attempt (#661).
      void accountsApi.cancelAccountLogin(attempt.profileKey).catch(() => {})
    }
    settlePendingWait()
    unlistenAll()
  }

  if (getCurrentInstance()) {
    onBeforeUnmount(dispose)
  }

  return {
    activeLogin,
    activeProfileKey,
    startLogin,
    reauthenticate,
    cancel,
    dispose,
  }
}

import { computed, ref } from 'vue'
import { accountsApi, type SpotifyApiConfig } from '@/api/accounts'
import {
  useWebviewLoginSession,
  safeAuthError,
  type AccountLoginOutcome,
  type AccountLoginPayload,
  type UseWebviewLoginSessionOptions,
} from '@/composables/useWebviewLoginSession'

export type ServiceLoginFlowResult =
  | { status: 'busy' }
  | { status: 'spotify_unconfigured' }
  | {
      status: 'settled'
      outcome: AccountLoginOutcome
      payload: AccountLoginPayload
      spotifyCredentialsError: boolean
    }
  | {
      status: 'error'
      error: unknown
      safeMessage: string
      spotifyCredentialsError: boolean
    }

export interface UseServiceLoginFlowOptions extends UseWebviewLoginSessionOptions {
  /**
   * Invoked when Spotify API credentials are missing (pre-check returns
   * `configured: false`) or when a login attempt fails with a Spotify
   * credentials error.
   */
  onSpotifyCredentialsRequired?: () => void
  /**
   * Optional hook invoked right before launching the in-app WebView / PKCE
   * login attempt (after single-flight and Spotify pre-check guards pass).
   */
  onBeforeStart?: (serviceId: string) => void | Promise<void>
}

/**
 * S196: the Spotify connect flow resolves its API credentials from DB settings
 * first. Loading the status here rehydrates that backend cache before any
 * connect attempt, and lets callers guide the user to the config panel.
 *
 * Returns `null` when the read itself fails so callers do not falsely treat a
 * read failure as missing credentials (#609).
 */
export async function ensureSpotifyApiConfigLoaded(): Promise<SpotifyApiConfig | null> {
  try {
    return await accountsApi.getSpotifyApiConfig()
  } catch (err) {
    console.warn('Failed to preload Spotify settings:', err)
    return null
  }
}

export function isSpotifyCredentialsError(errorMsg: string): boolean {
  return errorMsg.includes('SPOTIFY_CLIENT_ID') || errorMsg.includes('SPOTIFY_CLIENT_SECRET')
}

/**
 * Shared login orchestration composable used by both Settings and Accounts.
 *
 * Wraps `useWebviewLoginSession` with:
 * - single-flight login protection (`authLoading` / `isConnecting`)
 * - Spotify API credentials pre-check (`spotifyConfig !== null && !spotifyConfig.configured`)
 * - Spotify credential error detection on failed outcomes and thrown errors
 */
export function useServiceLoginFlow(options: UseServiceLoginFlowOptions = {}) {
  const authLoading = ref<string | null>(null)
  const isConnecting = computed(() => authLoading.value !== null)

  const {
    activeLogin,
    activeProfileKey,
    startLogin,
    reauthenticate,
    cancel,
    dispose,
  } = useWebviewLoginSession({
    onCancelError: options.onCancelError,
  })

  async function runGuardedLogin(
    loadingKey: string,
    serviceId: string | null,
    execute: () => Promise<{ outcome: AccountLoginOutcome; payload: AccountLoginPayload }>,
  ): Promise<ServiceLoginFlowResult> {
    if (authLoading.value !== null) {
      return { status: 'busy' }
    }
    authLoading.value = loadingKey

    try {
      if (serviceId === 'spotify') {
        const spotifyConfig = await ensureSpotifyApiConfigLoaded()
        // #609: `null` means the read failed, not that credentials are missing.
        // Only a confirmed `configured: false` should open the setup dialog.
        if (spotifyConfig !== null && !spotifyConfig.configured) {
          options.onSpotifyCredentialsRequired?.()
          return { status: 'spotify_unconfigured' }
        }
      }

      if (serviceId) {
        void options.onBeforeStart?.(serviceId)
      }

      const { outcome, payload } = await execute()
      const spotifyCredentialsError =
        outcome === 'failed' &&
        serviceId === 'spotify' &&
        isSpotifyCredentialsError(String(payload.error ?? ''))

      return {
        status: 'settled',
        outcome,
        payload,
        spotifyCredentialsError,
      }
    } catch (error) {
      const spotifyCredentialsError = isSpotifyCredentialsError(String(error))
      if (spotifyCredentialsError) {
        options.onSpotifyCredentialsRequired?.()
      }
      return {
        status: 'error',
        error,
        safeMessage: safeAuthError(error),
        spotifyCredentialsError,
      }
    } finally {
      authLoading.value = null
    }
  }

  async function connectService(serviceId: string): Promise<ServiceLoginFlowResult> {
    return runGuardedLogin(serviceId, serviceId, () => startLogin(serviceId))
  }

  async function reauthenticateAccount(
    accountId: number,
    serviceId?: string | null,
  ): Promise<ServiceLoginFlowResult> {
    const fallbackService = serviceId ?? 'reauth'
    return runGuardedLogin(fallbackService, serviceId ?? null, () =>
      reauthenticate(accountId, fallbackService),
    )
  }

  return {
    authLoading,
    isConnecting,
    activeLogin,
    activeProfileKey,
    connectService,
    reauthenticateAccount,
    cancel,
    dispose,
  }
}

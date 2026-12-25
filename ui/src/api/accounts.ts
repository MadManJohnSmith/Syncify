/**
 * Accounts API
 * 
 * Tauri commands for service accounts and authentication.
 */

import { invokeCommand } from './tauri';

export const debugDeezerCookieProbe = (): Promise<string> =>
    invokeCommand('debug_deezer_cookie_probe');
import { asArray, asNumber, asRecord, asString, maskEmail, optionalBoolean, optionalString } from './normalize';
import type {
    Service,
    Account,
    AccountLifecycleState,
    ServiceStatus,
    SessionStatus,
    AuthResult,
    ImportResult,
    ImportPreferences,
    ServiceSyncResult,
    ServiceAuthStatus,
    SubscriptionStatus,
    SubscriptionValidity,
    AccountPause,
    AccountPauseReason,
} from './types';

/**
 * Normalize an ImportResult so counts default to 0 and errors is always an array.
 */
function normalizeImportResult(raw: unknown): ImportResult {
    const rec = asRecord(raw);
    return {
        imported: asNumber(rec?.imported),
        skipped: asNumber(rec?.skipped),
        errors: Array.isArray(rec?.errors) ? (rec.errors as string[]) : [],
    };
}

// ==============================================
// SERVICES
// ==============================================

/**
 * Get all available services
 */
export async function getServices(): Promise<Service[]> {
    const raw = await invokeCommand<unknown>('get_services');
    // Array identity is preserved intentionally: views hold and mutate fetched
    // objects across refreshes, so only non-array payloads are substituted.
    return asArray<Service>(raw);
}

/**
 * Get service statuses (legacy)
 *
 * ADR-0007 decision 7: `account_email` is masked here, at the IPC boundary, so
 * no view or export can render the full address. Masking is in place to keep
 * the array identity callers rely on.
 */
export async function getServiceStatuses(): Promise<ServiceStatus[]> {
    const raw = await invokeCommand<unknown>('get_service_statuses');
    const statuses = asArray<ServiceStatus>(raw);
    for (const status of statuses) {
        if (status) status.account_email = maskEmail(status.account_email);
    }
    return statuses;
}

export type SoundCloudDownloadState = 'ready' | 'not_connected' | 'reconnect' | 'unreachable';

/** Live state of the native SoundCloud download adapter. */
export async function getSoundCloudDownloadStatus(): Promise<SoundCloudDownloadState> {
    const raw = asRecord(await invokeCommand<unknown>('get_soundcloud_download_status'));
    const state = asString(raw?.state);
    return state === 'ready' || state === 'not_connected' || state === 'reconnect' ? state : 'unreachable';
}

// ==============================================
// ACCOUNTS
// ==============================================

/**
 * Get all connected accounts
 *
 * ADR-0007 decision 7: every `email` is masked here, at the IPC boundary, so
 * the full address never reaches UI state, cards or exported reports. Identity
 * resolution downstream works on the masked form.
 */
export async function getAccounts(): Promise<Account[]> {
    const raw = await invokeCommand<unknown>('get_accounts');
    const accounts = asArray<Account>(raw);
    for (const account of accounts) {
        if (account) account.email = maskEmail(account.email);
    }
    return accounts;
}

/**
 * #750: la dirección completa de una cuenta, solo cuando el usuario la pide con
 * un clic. No se guarda ni se registra.
 */
export async function revealAccountEmail(accountId: number): Promise<string | null> {
    const accounts = asArray<Account>(await invokeCommand<unknown>('get_accounts'));
    return accounts.find(account => account?.id === accountId)?.email ?? null;
}

const SUBSCRIPTION_STATUSES: readonly SubscriptionStatus[] = ['unknown', 'active', 'expired']

function normalizeSubscriptionValidity(raw: unknown): SubscriptionValidity | null {
    const rec = asRecord(raw);
    if (!rec) return null;
    const accountId = asNumber(rec.account_id, Number.NaN);
    if (!Number.isFinite(accountId)) return null;
    const routesDownloads = optionalBoolean(rec.routes_downloads);
    if (routesDownloads === undefined) return null;
    const status = asString(rec.status);
    return {
        account_id: accountId,
        status: SUBSCRIPTION_STATUSES.includes(status as SubscriptionStatus)
            ? (status as SubscriptionStatus)
            : 'unknown',
        valid_until: optionalString(rec.valid_until),
        checked_at: optionalString(rec.checked_at),
        plan: optionalString(rec.plan),
        routes_downloads: routesDownloads,
        serves_previews: rec.serves_previews === true,
    };
}

/**
 * Subscription validity per account (90c, #445).
 *
 * Additive read surface over `get_accounts_subscription_validity`: status read
 * from the provider, its validity instant, the last check and whether the
 * account still routes downloads. A missing instant stays `null` — the UI must
 * never turn absence into a date.
 */
export async function getAccountsSubscriptionValidity(): Promise<SubscriptionValidity[]> {
    const raw = await invokeCommand<unknown>('get_accounts_subscription_validity');
    return asArray<unknown>(raw)
        .map(normalizeSubscriptionValidity)
        .filter((row): row is SubscriptionValidity => row !== null);
}

const ACCOUNT_PAUSE_REASONS: readonly AccountPauseReason[] = [
    'invalid_credentials',
    'provider_unavailable',
    'network',
]

function normalizeAccountPause(raw: unknown): AccountPause | null {
    const rec = asRecord(raw);
    if (!rec) return null;
    const accountId = asNumber(rec.account_id, Number.NaN);
    if (!Number.isFinite(accountId)) return null;
    const rawReason = asString(rec.reason);
    const reason = ACCOUNT_PAUSE_REASONS.includes(rawReason as AccountPauseReason)
        ? (rawReason as AccountPauseReason)
        : null;
    return {
        account_id: accountId,
        service: asString(rec.service),
        paused: rec.paused === true,
        reason,
        failure: optionalString(rec.failure),
        retry_at: optionalString(rec.retry_at),
    };
}

/**
 * Pausa/backoff por cuenta (87b, #449).
 *
 * Superficie aditiva sobre `get_account_pauses`: la ficha distingue una
 * credencial rechazada (pausada, acción de reautenticar) de un proveedor o una
 * red no disponibles (la cuenta se reintenta con backoff y `retry_at` lo dice).
 * Un payload ilegible se descarta en vez de inventar un estado.
 */
export async function getAccountPauses(): Promise<AccountPause[]> {
    const raw = await invokeCommand<unknown>('get_account_pauses');
    return asArray<unknown>(raw)
        .map(normalizeAccountPause)
        .filter((row): row is AccountPause => row !== null);
}

/**
 * Reautentica UNA cuenta concreta desde su ficha (87b, #449).
 *
 * Abre el mismo webview del login, pero resolviendo el servicio en el backend
 * desde la fila de la cuenta. La vista espera los eventos `account-login-*` y,
 * al completar, el guardado existente limpia la pausa solo en esa cuenta.
 */
export async function reauthenticateAccount(accountId: number): Promise<AccountLoginStart> {
    return invokeCommand<AccountLoginStart>('reauthenticate_account', { accountId });
}

/**
 * Add a new account
 */
export async function addAccount(params: {
    service_id: number;
    display_name: string;
    email?: string;
    credentials_json: string;
}): Promise<number> {
    return invokeCommand<number>('add_account', params);
}

/**
 * Remove an account
 */
export async function removeAccount(id: number): Promise<void> {
    return invokeCommand<void>('remove_account', { accountId: id });
}

/** Result of a lifecycle transition (`set_account_state`). */
export interface AccountLifecycleChange {
    account_id: number;
    service_id: number;
    service: string;
    old_state: string;
    new_state: AccountLifecycleState;
    is_active: boolean;
    changed: boolean;
}

/**
 * Set the lifecycle state of an account (issue #85, ADR-0007 decision 3).
 * Disabling or archiving stops sync and downloads of that account; enabling
 * restores them. Deleting is a separate command.
 */
export async function setAccountState(
    id: number,
    newState: AccountLifecycleState,
): Promise<AccountLifecycleChange> {
    return invokeCommand<AccountLifecycleChange>('set_account_state', {
        accountId: id,
        newState,
    });
}

/** Result of `delete_account` (issue #85). */
export interface AccountDeletionSummary {
    account_id: number;
    service: string;
    delete_audio: boolean;
    audio_files_deleted: number;
}

/**
 * Delete an account and the rows it owns. Canonical tracks, track sources and
 * downloaded files are preserved; audio files are only deleted when the
 * explicit `deleteAudio` checkbox is set.
 */
export async function deleteAccount(id: number, deleteAudio: boolean): Promise<AccountDeletionSummary> {
    return invokeCommand<AccountDeletionSummary>('delete_account', {
        accountId: id,
        deleteAudio,
    });
}

/** Result of `logout_account` (issue #91, ADR-0007 decision 9). */
export interface AccountLogoutSummary {
    account_id: number;
    service_id: number;
    service: string;
    /** Lifecycle state kept intact: logging out is not disabling or archiving. */
    state: AccountLifecycleState;
    is_active: boolean;
    /** Sister account that inherited the active slot, when there was one. */
    new_active_account_id: number | null;
    remaining_accounts: number;
    /** Profiles (row and encrypted archive) removed for this account. */
    profiles_deleted: number;
}

/**
 * Log out one account: delete its stored credential and encrypted webview
 * profile, keep the account row and its library, and leave the account
 * "logged out" so sync and downloads stop until it is re-authenticated.
 */
export async function logoutAccount(id: number): Promise<AccountLogoutSummary> {
    return invokeCommand<AccountLogoutSummary>('logout_account', { accountId: id });
}

/** Summary returned by `reset_account_sync_data`. */
export interface AccountSyncResetSummary {
    account_id: number;
    service: string;
    library_entries: number;
    playlists: number;
    favorites: number;
}

/**
 * Delete one account's imported data (library entries, favorites, playlists
 * and import counters) so the next sync re-imports it from scratch. The
 * account, its credentials, downloads and every other account are preserved.
 */
export async function resetAccountSyncData(id: number): Promise<AccountSyncResetSummary> {
    return invokeCommand<AccountSyncResetSummary>('reset_account_sync_data', { accountId: id });
}

/** Counts returned by `refresh_account_identities`; never identities themselves. */
export interface IdentityRefreshSummary {
    checked: number;
    updated: number;
    unresolved: number;
}

/**
 * Ask the backend to refresh the identity (email/username) of accounts that
 * are still indistinguishable from their siblings. Best effort: failures are
 * silent and retried on the next accounts view open.
 */
export async function refreshAccountIdentities(): Promise<IdentityRefreshSummary> {
    return invokeCommand<IdentityRefreshSummary>('refresh_account_identities');
}

/**
 * Give one account a user-chosen name. The backend marks it as custom so
 * logins and the automatic refresh never overwrite it.
 */
export async function setAccountDisplayName(id: number, name: string): Promise<void> {
    return invokeCommand<void>('set_account_display_name', { accountId: id, name });
}

/**
 * Toggle account active status
 */
export async function toggleAccountActive(id: number, isActive: boolean): Promise<void> {
    return invokeCommand<void>('toggle_account_active', { accountId: id, isActive });
}

/**
 * Update account sync time
 */
export async function setActiveAccount(id: number): Promise<void> {
    return invokeCommand<void>('set_active_account', { accountId: id });
}

export async function updateAccountSyncTime(id: number): Promise<void> {
    return invokeCommand<void>('update_account_sync_time', { accountId: id });
}

// ==============================================
// AUTHENTICATION
// ==============================================

/**
 * Start auth flow and save credentials
 */
export async function startAuthAndSave(service: string): Promise<AuthResult> {
    return invokeCommand<AuthResult>('start_auth_and_save', { service });
}

/**
 * Start auth flow (without saving)
 */
export async function startAuth(service: string, action: string): Promise<AuthResult> {
    return invokeCommand<AuthResult>('start_auth', { service, action });
}

/**
 * Get auth status for a service
 */
export async function getAuthStatus(service: string): Promise<AuthResult> {
    return invokeCommand<AuthResult>('get_auth_status', { service });
}

/**
 * Check auth status for a service (alias to getAuthStatus)
 */
export async function checkAuthStatus(service: string): Promise<AuthResult> {
    return getAuthStatus(service);
}

/**
 * Logout from a service
 */
export async function logoutService(service: string, accountId?: number | null): Promise<AuthResult> {
    return invokeCommand<AuthResult>('logout_service', { service, accountId: accountId ?? null });
}

/**
 * Validate all connected sessions
 */
export async function validateAllSessions(): Promise<SessionStatus[]> {
    const raw = await invokeCommand<unknown>('validate_all_sessions');
    return asArray<SessionStatus>(raw).filter((s) => asRecord(s) !== null);
}

// ==============================================
// SPOTIFY AUTH
// ==============================================

/**
 * Start Spotify OAuth flow
 */
export async function startSpotifyAuth(): Promise<string> {
    return invokeCommand<string>('start_spotify_auth');
}

/**
 * Handle Spotify OAuth callback
 */
export async function spotifyAuthCallback(code: string): Promise<string> {
    return invokeCommand<string>('spotify_auth_callback', { code });
}

/**
 * Authenticate Spotify via native WebView2 window (S65)
 * Bypasses Playwright/headless Chromium WAF restrictions
 */
export async function spotifyAuthWebview(): Promise<AuthResult> {
    return invokeCommand<AuthResult>('spotify_auth_webview');
}

// ==============================================
// IN-APP LOGIN PER ACCOUNT (issue #84)
// ==============================================

/** Shape returned by `start_account_login` once the webview window is up. */
export interface AccountLoginStart {
    service: string;
    /** Identifies the attempt's temporary webview profile and the window. */
    profile_key: string;
    /** Cuenta objetivo cuando el intento vino de `reauthenticate_account`. */
    account_id?: number;
}

/**
 * Start the in-app login for a service: opens the webview window with a
 * `profile_key` per attempt and captures ONLY the provider artifact (cookie or
 * storage key). The result arrives through the `account-login-*` events; the
 * saved account itself is announced via `auth-state-updated`.
 */
export async function startAccountLogin(service: string): Promise<AccountLoginStart> {
    return invokeCommand<AccountLoginStart>('start_account_login', { service });
}

/**
 * Cancel an in-app login attempt: closes the window, deletes the temporary
 * profile and emits `account-login-cancelled`. No half-created account.
 * `cancelled: false` means the attempt had already finished: nothing to cancel
 * and nothing to undo (#565).
 */
export async function cancelAccountLogin(profileKey: string): Promise<{ cancelled: boolean; profile_key: string }> {
    return invokeCommand('cancel_account_login', { profileKey });
}

/**
 * `true` while the attempt is still registered in the backend (#565). The view
 * asks this once its terminal-event listeners are installed: an attempt can
 * finish and emit its event before those listeners exist, and that event is
 * not replayed. Knowing it is gone is what takes «Cancel» off the screen.
 */
export async function isAccountLoginActive(profileKey: string): Promise<boolean> {
    return invokeCommand<boolean>('account_login_active', { profileKey });
}

/** Terminal outcome the backend kept for a finished login attempt (#576). */
export interface AccountLoginRecordedOutcome {
    outcome: 'completed' | 'failed' | 'cancelled';
    payload: Record<string, unknown>;
}

/**
 * Outcome of an attempt that already finished, or `null` if it is still alive
 * or unknown (#576). An attempt that fails while starting (the login window
 * could not be created) emits `account-login-failed` before the view listens;
 * the backend keeps that outcome so the reason is not lost with the event.
 */
export async function getAccountLoginOutcome(profileKey: string): Promise<AccountLoginRecordedOutcome | null> {
    return invokeCommand<AccountLoginRecordedOutcome | null>('account_login_outcome', { profileKey });
}

/**
 * #546: authorization link of the running Tidal PKCE login, to open it in any
 * browser (another device works too).
 */
export async function getTidalLoginLink(profileKey: string): Promise<string> {
    return invokeCommand<string>('get_tidal_login_link', { profileKey });
}

/**
 * #765: opens the running Tidal PKCE login in the system browser. Offered as a
 * fallback when the app's own window did not finish within 60 s.
 */
export async function openTidalLoginInBrowser(profileKey: string): Promise<void> {
    return invokeCommand<void>('open_tidal_login_in_browser', { profileKey });
}

/**
 * #765: whether the backend already offered the browser fallback for this
 * attempt. The offer event is not replayed, so the view asks once its listener
 * is installed.
 */
export async function isTidalFallbackOffered(profileKey: string): Promise<boolean> {
    return invokeCommand<boolean>('tidal_login_fallback_offered', { profileKey });
}

/**
 * #546: finishes the running Tidal PKCE login with the address the browser
 * landed on (`https://tidal.com/android/login/auth?code=…`).
 */
export async function submitTidalLoginRedirect(profileKey: string, redirectUrl: string): Promise<void> {
    return invokeCommand<void>('submit_tidal_login_redirect', { profileKey, redirectUrl });
}

// ==============================================
// SPOTIFY API CREDENTIALS (Sprint S196)
// ==============================================

/** Redirect URI the packaged app's OAuth window binds; users must register
 *  EXACTLY this URI in their Spotify dashboard app. Must stay in sync with
 *  `SPOTIFY_DEFAULT_REDIRECT_URI` (src-tauri/src/services/spotify.rs). */
export const SPOTIFY_DEFAULT_REDIRECT_URI = 'http://127.0.0.1:8888/callback';

/** User-visible status of the Spotify developer credentials.
 *  The secret is NEVER returned by the backend: only a `****last4` mask. */
export interface SpotifyApiConfig {
    clientId: string;
    /** Masked secret ('****abcd') or '' when not configured. */
    secretMask: string;
    /** Effective redirect URI shown read-only in the UI. */
    redirectUri: string;
    /** True when both client id and secret are present in DB settings. */
    configured: boolean;
}

/**
 * Load the Spotify API credentials status from DB settings.
 * Also rehydrates the backend credential cache (BD > env resolution).
 */
export async function getSpotifyApiConfig(): Promise<SpotifyApiConfig> {
    const kv = await invokeCommand<Record<string, string>>('get_kv_settings', {
        keys: ['spotify_client_id', 'spotify_client_secret', 'spotify_redirect_uri'],
    });
    const clientId = (kv['spotify_client_id'] ?? '').trim();
    const secretMask = (kv['spotify_client_secret'] ?? '').trim();
    const storedRedirect = (kv['spotify_redirect_uri'] ?? '').trim();
    return {
        clientId,
        secretMask,
        redirectUri: storedRedirect !== '' ? storedRedirect : SPOTIFY_DEFAULT_REDIRECT_URI,
        configured: clientId !== '' && secretMask.startsWith('****'),
    };
}

/**
 * Persist the Spotify API credentials (BD settings; secret encrypted at rest).
 *
 * - `clientSecret === null` → keep the currently stored secret untouched.
 * - `clientSecret === ''`   → explicitly clear it.
 * - any other value         → replace it (sent encrypted by the backend).
 */
export async function saveSpotifyApiConfig(
    clientId: string,
    clientSecret: string | null,
    redirectUri: string
): Promise<void> {
    const settings: Record<string, string> = {
        spotify_client_id: clientId.trim(),
        spotify_redirect_uri: redirectUri.trim(),
    };
    if (clientSecret !== null) {
        settings.spotify_client_secret = clientSecret;
    }
    await invokeCommand('save_settings_batch', { settings });
}

// ==============================================
// IMPORT
// ==============================================

/**
 * Import from a specific service (dispatches to appropriate importer)
 */
export async function importService(serviceName: string): Promise<string> {
    return invokeCommand<string>('import_service', { serviceName });
}

/**
 * Import Spotify library
 */
export async function importSpotifyLibrary(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_spotify_library'));
}

/**
 * Import Spotify playlists and their tracks
 */
export async function importSpotifyPlaylists(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_spotify_playlists'));
}

/**
 * Import Qobuz library
 */
export async function importQobuzLibrary(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_qobuz_library'));
}

/**
 * Import Qobuz playlists
 */
export async function importQobuzPlaylists(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_qobuz_playlists'));
}

/**
 * Import Tidal library
 */
export async function importTidalLibrary(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_tidal_library'));
}

/**
 * Import Deezer library
 */
export async function importDeezerLibrary(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_deezer_library'));
}

/**
 * Import SoundCloud library
 */
export async function importSoundCloudLibrary(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_soundcloud_library'));
}

/**
 * Import Apple Music library
 */
export async function importAppleMusicLibrary(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_apple_music_library'));
}

/**
 * Perform unified sync for a service with real auth verification and granular preferences
 */
export async function syncService(
    service: string,
    accountId?: number | null,
    preferences?: ImportPreferences | null
): Promise<ServiceSyncResult> {
    return invokeCommand<ServiceSyncResult>('sync_service', {
        service,
        accountId: accountId ?? null,
        preferences: preferences ?? null,
    });
}

/**
 * Get granular import preferences for a service from backend
 */
export async function getServiceImportPreferences(service: string): Promise<ImportPreferences> {
    return invokeCommand<ImportPreferences>('get_service_import_preferences', { service });
}

/**
 * Update granular import preferences for a service in backend
 */
export async function updateServiceImportPreferences(preferences: ImportPreferences): Promise<ImportPreferences> {
    return invokeCommand<ImportPreferences>('update_service_import_preferences', { preferences });
}

// Export as namespace

// ==============================================
// SERVICE MAINTENANCE (IN-5: exposed backend capabilities)
// ==============================================

/**
 * Enrich album metadata (label, UPC) for Spotify albums.
 */
export async function enrichAlbumMetadata(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('enrich_album_metadata'));
}

/**
 * Enrich album metadata (label, UPC) for Qobuz albums.
 */
export async function enrichQobuzAlbumMetadata(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('enrich_qobuz_album_metadata'));
}

/**
 * Import Qobuz purchased tracks into the library with is_purchased = 1 (TASK-108).
 */
export async function importQobuzPurchases(): Promise<ImportResult> {
    return normalizeImportResult(await invokeCommand<unknown>('import_qobuz_purchases'));
}

/**
 * Refresh the Spotify session access token via the auth bridge (SEC-022).
 */
export async function refreshSpotifySession(spDc: string): Promise<AuthResult> {
    return invokeCommand<AuthResult>('refresh_spotify_session', { spDc });
}

/**
 * Perform a real authentication check against the provider for a service.
 */
export async function getServiceAuthStatus(
    service: string,
    accountId?: number
): Promise<ServiceAuthStatus> {
    const raw = await invokeCommand<unknown>('get_service_auth_status', {
        service,
        accountId: accountId ?? null
    });
    const rec = asRecord(raw);
    const VALID_STATUSES = ['connected_valid', 'requires_auth', 'expired', 'missing', 'error'] as const;
    type AuthStatus = (typeof VALID_STATUSES)[number];
    const rawStatus = String(rec?.status ?? 'error');
    const status: AuthStatus = (VALID_STATUSES as readonly string[]).includes(rawStatus)
        ? (rawStatus as AuthStatus)
        : 'error';
    return {
        service: String(rec?.service ?? service),
        account_id: rec?.account_id == null ? null : asNumber(rec.account_id),
        status,
        is_authenticated: rec?.is_authenticated === true,
        credentials_valid: rec?.credentials_valid === true,
        credentials_expired: rec?.credentials_expired === true,
        credentials_invalid: rec?.credentials_invalid === true,
        is_active: rec?.is_active === true,
        sync_available: rec?.sync_available === true,
        download_entitled: rec?.download_entitled === true,
        download_auth_failed: rec?.download_auth_failed === true,
    };
}

/** Result of purging accounts with irrecoverable credentials. */
export interface StaleCredentialAccount {
    id: number;
    service: string;
    label: string;
}

export interface PurgeStaleCredentialsResult {
    purged_count: number;
    accounts: StaleCredentialAccount[];
}

/**
 * Detect and flag accounts whose credentials cannot be decrypted on this
 * machine (OS keychain mismatch), so the UI can show them as requiring re-auth.
 */
export async function purgeStaleCredentials(): Promise<PurgeStaleCredentialsResult> {
    const raw = await invokeCommand<unknown>('purge_stale_credentials');
    // Rust returns a tuple: (count, Vec<accounts to reconnect>)
    const arr = Array.isArray(raw) ? raw : [];
    const count = asNumber(arr[0]);
    const accounts = Array.isArray(arr[1]) ? (arr[1] as StaleCredentialAccount[]) : [];
    return { purged_count: count, accounts };
}

export const accountsApi = {
    // Services
    getServices,
    getServiceStatuses,
    // Accounts
    getAccounts,
    revealAccountEmail,
    getAccountsSubscriptionValidity,
    getAccountPauses,
    reauthenticateAccount,
    addAccount,
    removeAccount,
    setAccountState,
    logoutAccount,
    deleteAccount,
    resetAccountSyncData,
    refreshAccountIdentities,
    setAccountDisplayName,
    toggleAccountActive,
    setActiveAccount,
    updateAccountSyncTime,
    // Auth
    startAuthAndSave,
    startAuth,
    getAuthStatus,
    checkAuthStatus,
    logoutService,
    validateAllSessions,
    // Spotify
    startSpotifyAuth,
    spotifyAuthCallback,
    spotifyAuthWebview,
    // In-app login per account (issue #84)
    startAccountLogin,
    cancelAccountLogin,
    isAccountLoginActive,
    getAccountLoginOutcome,
    getTidalLoginLink,
    openTidalLoginInBrowser,
    isTidalFallbackOffered,
    submitTidalLoginRedirect,
    getSpotifyApiConfig,
    saveSpotifyApiConfig,
    // Import
    syncService,
    getServiceImportPreferences,
    updateServiceImportPreferences,
    importService,
    importSpotifyLibrary,
    importSpotifyPlaylists,
    importQobuzLibrary,
    importQobuzPlaylists,
    importTidalLibrary,
    importDeezerLibrary,
    importSoundCloudLibrary,
    importAppleMusicLibrary,
    // Maintenance
    enrichAlbumMetadata,
    enrichQobuzAlbumMetadata,
    importQobuzPurchases,
    refreshSpotifySession,
    getServiceAuthStatus,
    purgeStaleCredentials,
};


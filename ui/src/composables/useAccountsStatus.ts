import { formatServiceName } from '@/composables/useGlobalTasks'
/**
 * useAccountsStatus - Composable for service account status management
 *
 * Extracted from AccountsView.vue (S44) to reduce component complexity.
 * Handles: fetching service statuses, reactive error handling and toast notifications (TASK-16),
 * computed service list with UI styling, and formatting helpers.
 *
 * This module also owns the account identity helpers (`resolveAccountIdentity`,
 * `formatAccountLabel`, ...). They are exported here — and imported by
 * SettingsServices.vue — because this composable is the single owner of the
 * account-status data model: it is the only place identity is resolved, so
 * AccountsView and SettingsServices cannot diverge on what an account is
 * labelled as. Identity rules: validated email first, validated human
 * display_name second, otherwise "Identity not provided" — never an id,
 * a cookie-like string, or a token. Emails arrive already masked from the API
 * layer (`maskEmail` in api/normalize.ts, ADR-0007 decision 7): this module
 * only ever sees and renders the masked address.
 */

import { parseSqliteUtc } from '@/utils/statusTelemetry'
import { ref, computed } from 'vue'
import { accountsApi } from '@/api/accounts'
import { useToast } from '@/composables/useToast'
import type { Service, Account, ServiceStatus, StoredCredentialState, SubscriptionValidity, AccountPause } from '@/api/types'

// Service icon/style mappings.
// Icons use the canonical Material Symbols set (the same vocabulary used by
// the settings cards) instead of arbitrary emoji, so Accounts cards look like
// the rest of the app and stay consistent across platforms/fonts.
export const SERVICE_ICON_SYMBOLS: Record<string, string> = {
  'spotify': 'library_music',
  'apple': 'music_note',
  'apple_music': 'music_note',
  'qobuz': 'album',
  'tidal': 'waves',
  'deezer': 'graphic_eq',
  'soundcloud': 'cloud_queue',
}

const SERVICE_BG_CLASSES: Record<string, string> = {
  'spotify': 'bg-provider-spotify/10 text-provider-spotify',
  'apple': 'bg-provider-apple/10 text-provider-apple',
  'apple_music': 'bg-provider-apple/10 text-provider-apple',
  'qobuz': 'bg-provider-qobuz/10 text-provider-qobuz',
  'tidal': 'bg-provider-tidal/10 text-provider-tidal',
  'deezer': 'bg-provider-deezer/10 text-provider-deezer',
  'soundcloud': 'bg-provider-soundcloud/10 text-provider-soundcloud',
}

export type ServiceAccountStatus = 'connected' | 'disconnected' | 'expiring' | 'invalid' | 'syncing' | 'error'

interface AccountImportSnapshot {
  account_id: number
  collection: string
  reported_total: number | null
  imported_total: number
  scanned_at: string
  completeness: string
}

export interface AccountCountDisplay {
  accountId: number
  label: string
  reported: string
  imported: string
  completeness: string
  stale: boolean
  scannedAt: string | null
}

export interface ServiceCardData {
  id: string
  name: string
  icon: string
  bgClass: string
  status: 'connected' | 'disconnected' | 'expiring' | 'invalid'
  importedTracks: string
  /** Provider snapshots count occurrences; overlap across accounts is intentional. */
  reportedTracks: string
  accountCounts: AccountCountDisplay[]
  favoriteTracks: string
  playlists: string
  lastSync: string
  /** @deprecated use identityLabel — raw backend string, may be opaque. */
  email: string
  accounts: Account[]
  invalidReason?: string | null
  lastAuthError?: string | null
  // Identity of the account shown on the card (resolved with the shared rules).
  /** Safe identity label for the primary account of this service. */
  identityLabel: string
  /** Email of the primary account when it is a validated identity, else null. */
  identityEmail: string | null
  identitySource: IdentitySource
  /** Number of accounts linked to this service. */
  accountCount: number
  /** Whether the service has more than one account to manage. */
  hasMultipleAccounts: boolean
  /** id of the account the card reports, or null when there is none. */
  primaryAccountId: number | null
}

// ==============================================
// ACCOUNT IDENTITY (shared source of truth)
// ==============================================

export interface AccountIdentityInput {
  display_name?: string | null
  email?: string | null
  is_active?: boolean | null
  id?: number | null
  credentials_invalid?: boolean | null
  /** Masked stored-credential state. Never a credential value. */
  credential_state?: StoredCredentialState | null
}

/** An account row as it is listed in the UI: an identity plus its row id. */
export interface AccountRow extends AccountIdentityInput {
  id: number
}

export type IdentitySource = 'email' | 'display_name' | 'none'

export interface ResolvedIdentity {
  /** Exactly what the UI should render for this account. */
  label: string
  /** Validated email, when displayed. Email is identity, never a secret. */
  email: string | null
  /** Validated human display name, when present. */
  displayName: string | null
  /** Which field the label came from. */
  source: IdentitySource
}

/** Shown whenever the backend provided no usable identity. */
export const NO_IDENTITY_LABEL = 'Identity not provided'

/** Syntactically valid email (email is identity data, not a credential). */
export function isValidEmail(value: string): boolean {
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(value)
}

/**
 * SP-03: detects opaque identifiers and credential-like placeholders that must
 * never be rendered as if they were a person's identity.
 *
 * Matches long numeric ids, long hex/uuid-ish strings, internal `usr_*`
 * handles, and session/cookie/token placeholder names.
 */
export function isOpaqueIdentityString(value?: string | null): boolean {
  if (!value) return false
  const trimmed = value.trim()
  if (!trimmed) return false
  // Provider identifiers, internal placeholders, and session/cookie values
  // are never a readable, public-facing identity.
  return /^\d{5,}$/.test(trimmed)
    || /^[0-9a-fA-F-]{20,}$/.test(trimmed)
    || /^usr_[0-9a-zA-Z]{12,}$/.test(trimmed)
    || /^(browser[_ -]?session|cookies?|cookie[_ -]?jar|session[_ -]?token|bearer)$/i.test(trimmed)
    || /^(sp_dc|sp_key|arl|auth_token|user_auth_token)\s*[:=]/i.test(trimmed)
}

/** The account email, but only when it is safe to display as identity. */
export function safeEmail(account: AccountIdentityInput | null | undefined): string | null {
  const email = account?.email
  if (!email) return null
  const trimmed = email.trim()
  if (!trimmed || isOpaqueIdentityString(trimmed) || !isValidEmail(trimmed)) return null
  return trimmed
}

/**
 * Service fallback names the backend writes when it found no real identity:
 * `{service} User` built from the raw service key ("qobuz", "apple_music").
 *
 * They are placeholders, not a person: every account of the same service
 * renders the same "Qobuz User", which is exactly the ambiguity the identity
 * work removes. A real email, username or custom name always wins over them,
 * and when nothing else exists the row shows the explicit placeholder instead
 * of pretending a provider default is an identity.
 */
export function isGenericServiceName(value?: string | null): boolean {
  if (!value) return false
  const trimmed = value.trim().toLowerCase()
  if (!trimmed) return false
  return /^(qobuz|tidal|deezer|soundcloud|spotify|apple[ _]?music)\s+user$/.test(trimmed)
}

/**
 * The account display name, but only when it is a human-readable name.
 *
 * A display_name that simply repeats the real email is dropped (the email slot
 * already shows it); an email stored in the display_name slot when there is no
 * separate email is still valid identity.
 */
export function safeDisplayName(account: AccountIdentityInput | null | undefined): string | null {
  const name = account?.display_name
  if (!name) return null
  const trimmed = name.trim()
  if (!trimmed || isOpaqueIdentityString(trimmed)) return null
  // The generic service fallback is not identity: with an email or a username
  // on file it must never be shown as the principal label.
  if (isGenericServiceName(trimmed)) return null
  const realEmail = safeEmail(account)
  if (trimmed.includes('@')) {
    return realEmail === null && isValidEmail(trimmed) ? trimmed : null
  }
  return trimmed
}

/**
 * Resolve a safe identity for an account. The returned `label` is exactly what
 * the UI renders — callers never concatenate the parts again, which keeps
 * AccountsView and SettingsServices from diverging.
 */
export function resolveAccountIdentity(
  account: AccountIdentityInput | null | undefined,
): ResolvedIdentity {
  const email = safeEmail(account)
  const displayName = safeDisplayName(account)
  if (email && displayName) {
    return { label: `${displayName} (${email})`, email, displayName, source: 'email' }
  }
  if (email) {
    return { label: email, email, displayName: null, source: 'email' }
  }
  if (displayName) {
    return { label: displayName, email: null, displayName, source: 'display_name' }
  }
  return { label: NO_IDENTITY_LABEL, email: null, displayName: null, source: 'none' }
}

/** Convenience wrapper returning only the display label. */
export function formatAccountLabel(account: AccountIdentityInput | null | undefined): string {
  return resolveAccountIdentity(account).label
}

/**
 * Account a service shows as "the" account on screen: the active one, else the
 * first real row, so a card never renders an empty identity while rows exist.
 */
export function pickPrimaryAccount<T extends AccountIdentityInput>(
  accounts: readonly T[] | null | undefined,
): T | null {
  if (!Array.isArray(accounts) || accounts.length === 0) return null
  const active = accounts.find(a => a && a.is_active === true)
  if (active) return active
  return accounts.find(a => a) ?? null
}

/** True when a service has more than one account to manage. */
export function hasMultipleAccounts(accounts: readonly AccountIdentityInput[] | null | undefined): boolean {
  return Array.isArray(accounts) && accounts.length > 1
}

/**
 * Sort accounts the way ADR-0007 decision 16 fixes the order: grouped by
 * service (the callers already scope per service) and alphabetical by the
 * editable label within. The order never depends on which account is active
 * or invalid, so using an account does not reshuffle the list. Equal labels
 * (twins before renaming) fall back to row id, which makes the order total
 * and stable across refreshes. Never drops a row and never mutates the input.
 */
export function orderedAccounts<T extends AccountRow>(accounts: readonly T[] | null | undefined): T[] {
  if (!Array.isArray(accounts)) return []
  const labelOf = (a: T) => resolveAccountIdentity(a).label
  return [...accounts].sort((a, b) => {
    const byLabel = labelOf(a).localeCompare(labelOf(b), undefined, { sensitivity: 'base' })
    if (byLabel !== 0) return byLabel
    return (a?.id ?? 0) - (b?.id ?? 0)
  })
}

/**
 * Secondary email line for an account row, or null.
 *
 * Only rendered when it is real, validated identity AND it is not already part
 * of the label — showing "Ana (ana@x.com)" followed by "ana@x.com" is the exact
 * duplicate-label rendering the accounts UI is supposed to avoid. Shared by
 * AccountsView and SettingsServices so both drop it under the same condition.
 */
export function accountRowEmail(account: AccountIdentityInput | null | undefined): string | null {
  if (!account) return null
  const identity = resolveAccountIdentity(account)
  if (!identity.email) return null
  // Already visible inside the label: either as the label itself
  // (`source === 'email'`) or as the "Name (email)" form.
  if (identity.label.includes(identity.email)) return null
  return identity.email
}

/**
 * One automatic identity refresh per app session.
 *
 * Opening the accounts view fires a best-effort provider pass that fills the
 * email/username of accounts still carrying the generic name. Repeated mounts
 * (navigation) must not repeat the network calls, so the claim is module
 * scoped: the flag lives exactly as long as the app session.
 */
let identityRefreshAttempted = false

/** Returns true only for the first call of the session. */
export function claimIdentityRefreshRun(): boolean {
  if (identityRefreshAttempted) return false
  identityRefreshAttempted = true
  return true
}

/** Test seam: lets a spec exercise the first-run behavior of the view. */
export function resetIdentityRefreshRunFlag(): void {
  identityRefreshAttempted = false
}

// ==============================================
// STORED CREDENTIAL STATE (masked — never a secret)
// ==============================================

/**
 * The masked credential state of an account.
 *
 * Copy of the backend `credential_state` when the backend sent it; otherwise a
 * conservative default that claims nothing, so an older backend cannot make the
 * UI report a stored credential the app never verified.
 */
export function storedCredentialState(
  account: AccountIdentityInput & { credential_state?: StoredCredentialState | null } | null | undefined,
): StoredCredentialState {
  const state = account?.credential_state
  if (!state) {
    return {
      kind: 'none',
      has_password: false,
      has_cookie: false,
      has_token: false,
      has_credential: false,
      auto_refreshable: false,
    }
  }
  return state
}

/** One-line, secret-free description of what an account stores. */
export function describeCredentialState(account: AccountIdentityInput | null | undefined): string {
  const state = storedCredentialState(account)
  if (!state.has_credential) return 'No stored credential'
  switch (state.kind) {
    case 'password':
      // Deliberately does NOT say the password is recoverable: it only says one
      // is on file. The value itself can never be displayed or exported.
      return 'Password on file (never shown)'
    case 'cookie':
      return 'Browser session cookie (expires; reconnect to renew)'
    case 'token':
      return 'Saved API token'
    case 'oauth':
      return state.auto_refreshable ? 'OAuth session (renews automatically)' : 'OAuth session'
    case 'mixed':
      return 'Multiple credentials on file'
    default:
      return 'Credential on file'
  }
}

/**
 * Material Symbols icon name for the credential kind, so the accounts card and
 * the settings list speak the same visual vocabulary.
 */
export function credentialStateIcon(account: AccountIdentityInput | null | undefined): string {
  const { kind } = storedCredentialState(account)
  switch (kind) {
    case 'password':
      return 'password'
    case 'cookie':
      return 'cookie'
    case 'token':
      return 'key'
    case 'oauth':
      return 'sync_lock'
    case 'mixed':
      return 'vpn_key'
    default:
      return 'lock_open'
  }
}

// ==============================================
// SUBSCRIPTION VALIDITY (90c, #445)
// ==============================================

/**
 * Render an instant the backend stored in UTC as `YYYY-MM-DD HH:MM UTC`.
 *
 * Returns `null` for an absent or unreadable value: a missing validity is
 * never formatted into a made-up date.
 */
export function formatSubscriptionInstant(value: string | null | undefined): string | null {
  if (!value) return null
  const date = parseSqliteUtc(value)
  if (!date) return null
  const iso = date.toISOString()
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`
}

export interface SubscriptionDisplay {
  status: 'unknown' | 'active' | 'expired'
  /** Short label for the card badge. */
  label: string
  /** Real detail (validity/check instant), or an explicit absence. */
  detail: string | null
  /** True when the backend no longer routes downloads to this account. */
  expired: boolean
  /** Warning copy when downloads are cut; null otherwise. */
  warning: string | null
}

/** Human label for a plan literal reported by a provider. */
export function formatSubscriptionPlan(plan: string): string {
  const normalized = plan.trim().toLowerCase()
  if (normalized === 'premium') return 'Premium'
  if (normalized === 'free') return 'Free'
  return plan.trim()
}

/**
 * Turn the backend validity into exactly what the card may render.
 *
 * `routes_downloads` is the backend's own decision (status plus date), so the
 * warning never re-derives expiry from the clock. When the provider gave no
 * date, `detail` says so instead of inventing one.
 *
 * A reported plan wins over the generic `Active` label: a Spotify Free account
 * is a real plan, not an unknown subscription. When the provider answered but
 * omitted the plan (Spotify does this for some development-mode apps),
 * `serviceId` lets the card say so instead of the stale `Not checked yet`.
 */
export function describeSubscription(
  validity: SubscriptionValidity | null | undefined,
  serviceId?: string | null,
): SubscriptionDisplay | null {
  if (!validity) return null
  const instant = formatSubscriptionInstant(validity.valid_until)
  const checked = formatSubscriptionInstant(validity.checked_at)
  const expired = !validity.routes_downloads || validity.status === 'expired'
  if (expired) {
    return {
      status: 'expired',
      label: 'Expired',
      detail: instant ? `Expired on ${instant}` : 'No end date reported',
      expired: true,
      warning: 'This subscription has ended: downloads are no longer routed to this account. Reconnect to refresh it.',
    }
  }
  const plan = validity.plan?.trim() ?? ''
  if (plan !== '') {
    return {
      status: validity.status,
      label: formatSubscriptionPlan(plan),
      detail: null,
      expired: false,
      warning: null,
    }
  }
  if (validity.status === 'active') {
    return {
      status: 'active',
      label: 'Active',
      detail: instant ? `Valid until ${instant}` : 'No expiration date reported',
      expired: false,
      warning: null,
    }
  }
  const spotifyWithoutPlan = serviceId?.toLowerCase() === 'spotify'
  return {
    status: 'unknown',
    label: 'Not reported',
    detail: checked
      ? spotifyWithoutPlan
        ? 'Spotify does not report the plan for this app'
        : `Provider has not reported a subscription (checked ${checked})`
      : 'Not checked yet',
    expired: false,
    warning: null,
  }
}

export function useAccountsStatus(customToast?: ReturnType<typeof useToast>) {
  const toast = customToast ?? useToast()
  const loading = ref(false)
  const isLoading = loading
  const error = ref<string | null>(null)
  const hasError = computed<boolean>(() => error.value !== null)

  const rawServices = ref<Service[]>([])
  const rawAccounts = ref<Account[]>([])
  const serviceStatuses = ref<ServiceStatus[]>([])
  // #445: vigencia real por cuenta, indexada por `account_id`. La llamada es
  // aditiva y best effort: un backend que aún no la publique deja la ficha sin
  // estado de suscripción, nunca inventado.
  const subscriptionValidities = ref<SubscriptionValidity[]>([])
  /** Pausa/backoff por cuenta (87b, #449): aditiva y best effort. */
  const accountPauses = ref<AccountPause[]>([])

  // Computed services with UI styling
  const services = computed<ServiceCardData[]>(() => {
    return serviceStatuses.value.map(status => {
      // Determine valid session status based on backend validation
      let cardStatus: 'connected' | 'disconnected' | 'expiring' | 'invalid' = 'disconnected'
      if (status.credentials_invalid) {
        cardStatus = 'invalid'
      } else if (status.connected) {
        cardStatus = 'connected'
      } else {
        cardStatus = 'disconnected'
      }

      const serviceAccounts = accountsForService(status.name)
      const identity = resolveAccountIdentity(pickPrimaryAccount(serviceAccounts))
      // Rust ServiceStatus serializes this additive snake_case field; older builds omit it.
      const snapshots = (status as ServiceStatus & { account_import_counts?: AccountImportSnapshot[] }).account_import_counts ?? []
      // Provider currently persists favorites/albums/playlists snapshots, not a
      // whole-library total. Show favorites as such, never invent a library total.
      const librarySnapshots = snapshots.filter(snapshot => snapshot.collection === 'favorites')
      const reported = librarySnapshots.every(snapshot => snapshot.reported_total != null)
        && librarySnapshots.length > 0
        ? librarySnapshots.reduce((sum, snapshot) => sum + (snapshot.reported_total ?? 0), 0).toLocaleString()
        : 'Not available'
      const accountCounts: AccountCountDisplay[] = orderedAccounts(serviceAccounts).map(account => {
        const snapshot = librarySnapshots.find(item => item.account_id === account.id)
        return {
          accountId: account.id,
          label: formatAccountLabel(account),
          reported: snapshot?.reported_total == null ? 'Not available' : snapshot.reported_total.toLocaleString(),
          imported: snapshot ? snapshot.imported_total.toLocaleString() : 'Not available',
          completeness: snapshot?.completeness ?? 'no data',
          stale: !snapshot || snapshot.completeness !== 'complete',
          scannedAt: snapshot?.scanned_at ?? null,
        }
      })

      // Card totals (AccountsView.vue). Fixed semantics — if this changes, update the labels too:
      // - importedTracks → "Total Imported": REAL total of the service's ACTIVE account
      //   (favorites + albums + playlists; each track counts once per account: UNIQUE(account_id, track_id)).
      //   Tracks duplicated in other accounts or services are NOT subtracted or split:
      //   each account shows its full real number.
      // - playlists → "Playlists": real playlist count of the active account.
      // - favoriteTracks → "Favorites": real favorited-track count of the active account (is_liked = 1).
      // Active account = accounts.is_active=1 ORDER BY id DESC LIMIT 1 (same rule as get_service_statuses).
      return {
        id: status.name.toLowerCase(),
        name: formatServiceName(status.name),
        icon: getServiceIcon(status.name),
        bgClass: getServiceBgClass(status.name),
        status: cardStatus,
        importedTracks: (status.library_count ?? 0).toLocaleString(), // real total, active account
        reportedTracks: reported,
        accountCounts,
        favoriteTracks: (status.favorites_count ?? 0).toLocaleString(), // real total, active account
        playlists: (status.playlists_count ?? 0).toLocaleString(), // real total, active account
        lastSync: status.last_synced ? formatTimeAgo(status.last_synced) : 'Never',
        email: status.account_email || '',
        accounts: serviceAccounts,
        invalidReason: status.invalid_reason,
        lastAuthError: status.last_auth_error,
        identityLabel: identity.label,
        identityEmail: identity.email,
        identitySource: identity.source,
        accountCount: serviceAccounts.length,
        hasMultipleAccounts: serviceAccounts.length > 1,
        primaryAccountId: pickPrimaryAccount(serviceAccounts)?.id ?? null,
      }
    })
  })

  function getServiceIcon(name: string): string {
    return SERVICE_ICON_SYMBOLS[name.toLowerCase()] || 'cloud'
  }

  function getServiceBgClass(name: string): string {
    return SERVICE_BG_CLASSES[name.toLowerCase()] || 'bg-elevated text-ink-2'
  }

  function formatTimeAgo(dateStr: string): string {
    // C-29/S-27: SQLite guarda UTC sin zona; new Date() lo leía como hora local.
    const date = parseSqliteUtc(dateStr) ?? new Date(NaN)
    const now = new Date()
    const diff = now.getTime() - date.getTime()
    const hours = Math.floor(diff / (1000 * 60 * 60))
    if (hours < 1) return 'Just now'
    if (hours < 24) return `${hours}h ago`
    const days = Math.floor(hours / 24)
    if (days === 1) return '1 day ago'
    return `${days} days ago`
  }

  /** Fetch all service data from backend with reactive error handling */
  async function fetchData() {
    // `error` solo se limpia cuando una lectura termina bien (#894): borrarlo al
    // empezar haría parpadear el aviso, o lo quitaría sin que nada se arreglara.
    isLoading.value = true
    try {
      const [servicesData, accountsData, statusesData, validityData, pauseData] = await Promise.all([
        accountsApi.getServices(),
        accountsApi.getAccounts(),
        accountsApi.getServiceStatuses(),
        // Best effort: the subscription surface must not take the whole card
        // down if this one read fails.
        accountsApi.getAccountsSubscriptionValidity().catch((): SubscriptionValidity[] => []),
        // #449: la pausa/backoff tampoco puede tumbar la tarjeta si falla.
        accountsApi.getAccountPauses().catch((): AccountPause[] => []),
      ])
      rawServices.value = servicesData
      rawAccounts.value = accountsData
      serviceStatuses.value = statusesData
      subscriptionValidities.value = validityData
      accountPauses.value = pauseData
      error.value = null
    } catch (e: unknown) {
      const errorMessage = e instanceof Error 
        ? e.message 
        : (typeof e === 'string' ? e : 'Error loading account status')
      error.value = errorMessage
      console.error('Failed to fetch accounts data:', e)
      toast.error('Error loading accounts', errorMessage)
    } finally {
      isLoading.value = false
    }
  }

  /** Retry or refresh accounts data */
  const retry = fetchData
  const refreshAccounts = fetchData

  /** List every account belonging to a service, including inactive ones. */
  function accountsForService(serviceId: string): Account[] {
    const service = rawServices.value.find(s => s.name.toLowerCase() === serviceId.toLowerCase())
    return service ? rawAccounts.value.filter(a => a.service_id === service.id) : []
  }

  function findAccountForService(serviceId: string): Account | undefined {
    const matches = accountsForService(serviceId)
    return matches.find(a => a.is_active) ?? matches[0]
  }

  /** Validity row for one account, or null when the backend did not report it. */
  function subscriptionValidityFor(accountId: number): SubscriptionValidity | null {
    return subscriptionValidities.value.find(row => row.account_id === accountId) ?? null
  }

  /** Pausa/backoff de una cuenta, o null cuando el backend no la reportó. */
  function accountPauseFor(accountId: number): AccountPause | null {
    return accountPauses.value.find(row => row.account_id === accountId) ?? null
  }

  return {
    loading,
    isLoading,
    error,
    hasError,
    rawServices,
    rawAccounts,
    serviceStatuses,
    subscriptionValidities,
    accountPauses,
    services,
    fetchData,
    refreshAccounts,
    retry,
    findAccountForService,
    subscriptionValidityFor,
    accountPauseFor,
    accountsForService,
    getServiceIcon,
    getServiceBgClass,
    formatTimeAgo,
    NO_IDENTITY_LABEL,
    resolveAccountIdentity,
    formatAccountLabel,
    pickPrimaryAccount,
    hasMultipleAccounts,
    orderedAccounts,
    accountRowEmail,
    // Subscription presentation helpers (90c, #445).
    describeSubscription,
    formatSubscriptionInstant,
    isOpaqueIdentityString,
    isValidEmail,
    safeEmail,
    safeDisplayName,
    // Masked stored-credential state.
    storedCredentialState,
    describeCredentialState,
    credentialStateIcon,
  }
}

// Barrel split from api/types.ts; tipos espejo de los comandos Rust.
// ==============================================
// SERVICE/ACCOUNT TYPES
// ==============================================

export interface Service {
    id: number;
    name: string;
    supports_download: number;
    max_quality: string | null;
    // Derived/optional fields for UI
    display_name?: string;
}

/**
 * Honest, secret-free summary of WHAT KIND of credential an account stores.
 *
 * `kind` and the booleans are the only data sent over IPC — never the password,
 * cookie or token itself. This is what lets the UI tell the truth about an
 * imported cookie-only account ("browser session cookie; reconnect to renew")
 * without ever revealing the credential or claiming a password is recoverable.
 */
export type StoredCredentialKind =
  | 'password'
  | 'cookie'
  | 'token'
  | 'oauth'
  | 'mixed'
  | 'none'

/**
 * Masked stored-credential state: what is stored and whether it can renew
 * itself. No field ever holds credential material.
 */
export interface StoredCredentialState {
  /** Which kind of credential the account holds. */
  kind: StoredCredentialKind
  /** True only when a username/email + password pair is stored. */
  has_password: boolean
  /** True when a browser/provider session cookie or session id is stored. */
  has_cookie: boolean
  /** True when any token-shaped secret (API token, OAuth token, cookie token) is stored. */
  has_token: boolean
  /** False when nothing usable is stored at all. */
  has_credential: boolean
  /** True when the credential can renew itself (OAuth refresh token). */
  auto_refreshable: boolean
}

/**
 * Ciclo de vida explícito de cuenta (issue #85, ADR-0007 decisión 3).
 * Eliminar no es un estado: la fila desaparece.
 */
export type AccountLifecycleState = 'enabled' | 'disabled' | 'archived';

export interface Account {
    id: number;
    service_id: number;
    service_name: string;
    display_name: string | null;
    email: string | null;
    is_active: boolean;
    /** Ciclo de vida; ausente en payloads legacy previos a la migración 0107. */
    state?: AccountLifecycleState;
    last_synced: string | null;
    created_at: string | null;
    credentials_invalid?: boolean;
    invalid_reason?: string | null;
    last_auth_error?: string | null;
    /** Masked stored-credential state (never the credential itself). */
    credential_state?: StoredCredentialState | null;
    /**
     * Streaming entitlement of this account: true confirmed, false
     * authenticated but without streaming (Qobuz serves a 30-second preview to
     * those), null when unknown.
     */
    streaming_entitled?: boolean | null;
}

/** Estado de suscripción que el backend leyó del proveedor (90a, #443). */
export type SubscriptionStatus = 'unknown' | 'active' | 'expired'

/**
 * Vigencia de la suscripción de UNA cuenta (90c, #445).
 *
 * `valid_until` y `checked_at` son `null` cuando el proveedor no los dio: la
 * UI no debe convertirlos en una fecha. `routes_downloads` es la decisión del
 * backend (el mismo predicado que corta el enrutado), no una conjetura.
 */
export interface SubscriptionValidity {
    account_id: number
    status: SubscriptionStatus
    /** Instante UTC del proveedor, o null si no lo publicó. */
    valid_until: string | null
    /** Última lectura del proveedor, o null si nunca se leyó. */
    checked_at: string | null
    /** Plan publicado por el proveedor (Spotify: `premium`/`free`), o null
     *  cuando no lo publicó. Nunca se inventa. */
    plan: string | null
    /** Falso cuando la cuenta ya no recibe descargas por vigencia. */
    routes_downloads: boolean
    /** Las últimas descargas fueron fragmentos de 30 s (#585). Solo avisa. */
    serves_previews: boolean
}

/** Por qué una cuenta está esperando o detenida (87b, #449). */
export type AccountPauseReason = 'invalid_credentials' | 'provider_unavailable' | 'network'

/**
 * Pausa/backoff de UNA cuenta (87b, #449).
 *
 * `paused` es `true` solo cuando el trabajo de la cuenta está detenido hasta
 * reautenticar. Un proveedor no disponible o una red caída NO pausan la
 * cuenta: se reintentan con backoff y `retry_at` dice cuándo. La vista debe
 * distinguir ambos casos y no ofrecer reautenticar como remedio de una caída.
 */
export interface AccountPause {
    account_id: number
    service: string
    paused: boolean
    reason: AccountPauseReason | null
    /** Taxonomía de #448: `auth_expired` | `provider_unavailable` | `network` | `permanent`. */
    failure: string | null
    /** Próximo reintento en RFC 3339 UTC, o null si no hay reintento programado. */
    retry_at: string | null
}

export interface ServiceStatus {
    name: string;
    connected: boolean;
    account_email: string | null;
    library_count: number;
    favorites_count: number;
    playlists_count: number;
    last_synced: string | null;
    credentials_invalid: boolean;
    invalid_reason?: string | null;
    last_auth_error?: string | null;
}

export interface SessionStatus {
    service: string;
    connected: boolean;
    valid: boolean;
    message: string;
    user_info: string | null;
}

// ==============================================
// AUTH TYPES
// ==============================================

export interface AuthResult {
    success: boolean;
    data: (Record<string, unknown> & { account_id?: number }) | null;
    error: string | null;
}

export interface ImportResult {
    imported: number;
    skipped: number;
    errors: string[];
}

export interface UrlParseResult {
    service: string;
    content_type: string;
    id: string;
    url: string;
    queue_id?: number | null;
    track_id?: number | null;
    title?: string | null;
    artist?: string | null;
    status?: string | null;
}

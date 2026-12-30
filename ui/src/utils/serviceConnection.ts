/**
 * C-28: un solo vocabulario para el estado de conexión de un servicio. Una
 * cuenta con credenciales vencidas no cuenta como conectada en ninguna vista.
 */
export type ServiceConnectionState = 'connected' | 'reconnect' | 'blocked' | 'checking' | 'disconnected'

export interface ServiceConnectionInput {
    connected?: boolean | null
    credentials_invalid?: boolean | null
    invalid_reason?: string | null
    invalidReason?: string | null
}

/** The provider blocked the account: signing in again does not fix it. */
export function isAccountBlocked(
    account: { invalid_reason?: string | null; invalidReason?: string | null } | null | undefined
): boolean {
    return (account?.invalid_reason ?? account?.invalidReason) === 'account_blocked'
}

/** Signed in, but the provider could not be asked yet: Syncify retries. */
export function isAccountChecking(
    account: { invalid_reason?: string | null; invalidReason?: string | null } | null | undefined
): boolean {
    return (account?.invalid_reason ?? account?.invalidReason) === 'check_pending'
}

/**
 * What to say instead of «Reconnect required» when reconnecting is not the way
 * out; null when it is.
 */
export function heldAccountNotice(
    account: { invalid_reason?: string | null; invalidReason?: string | null } | null | undefined,
    serviceName: string
): { badge: string; title: string; detail: string } | null {
    if (isAccountBlocked(account)) {
        return {
            badge: SERVICE_CONNECTION_LABELS.blocked,
            title: `${serviceName} blocked this account`,
            detail: `Contact ${serviceName} support. Reconnecting does not lift a block; once they lift it, reconnect so Syncify can check again.`,
        }
    }
    if (isAccountChecking(account)) {
        return {
            badge: SERVICE_CONNECTION_LABELS.checking,
            title: `Checking your ${serviceName} account`,
            detail: 'Syncify could not check it yet and will retry on its own.',
        }
    }
    return null
}

export const SERVICE_CONNECTION_LABELS: Readonly<Record<ServiceConnectionState, string>> = {
    connected: 'Connected',
    reconnect: 'Reconnect required',
    blocked: 'Account blocked',
    checking: 'Checking account',
    disconnected: 'Not connected',
}

export function serviceConnectionState(status: ServiceConnectionInput | null | undefined): ServiceConnectionState {
    if (!status) return 'disconnected'
    if (isAccountBlocked(status)) return 'blocked'
    if (isAccountChecking(status)) return 'checking'
    if (status.credentials_invalid) return 'reconnect'
    return status.connected ? 'connected' : 'disconnected'
}

export function serviceConnectionLabel(status: ServiceConnectionInput | null | undefined): string {
    return SERVICE_CONNECTION_LABELS[serviceConnectionState(status)]
}

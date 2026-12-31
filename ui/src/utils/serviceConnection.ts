import { ICONS, type IconName } from '@/design/icons'

/**
 * C-28: un solo vocabulario para el estado de conexión de un servicio. Una
 * cuenta con credenciales vencidas no cuenta como conectada en ninguna vista.
 */
export type ServiceConnectionState = 'connected' | 'reconnect' | 'blocked' | 'checking' | 'disconnected'

export type ServiceConnectionTone = 'ok' | 'warn' | 'error' | 'neutral'

export type ServiceReconnectPolicy = 'none' | 'primary' | 'secondary'

export interface ServiceConnectionDescriptor {
    state: ServiceConnectionState
    tone: ServiceConnectionTone
    serviceCardStatusType: 'success' | 'warning' | 'error'
    icon: IconName
    pillLabel: string
    label: string
    detail: string
    reconnectPolicy: ServiceReconnectPolicy
}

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

export const SERVICE_CONNECTION_DESCRIPTORS: Readonly<Record<ServiceConnectionState, ServiceConnectionDescriptor>> = {
    connected: {
        state: 'connected',
        tone: 'ok',
        serviceCardStatusType: 'success',
        icon: ICONS.status.success,
        pillLabel: 'Connected',
        label: SERVICE_CONNECTION_LABELS.connected,
        detail: 'Connected',
        reconnectPolicy: 'none',
    },
    checking: {
        state: 'checking',
        tone: 'warn',
        serviceCardStatusType: 'warning',
        icon: ICONS.status.rateLimited,
        pillLabel: 'Checking',
        label: SERVICE_CONNECTION_LABELS.checking,
        detail: 'Syncify could not check it yet and will retry on its own.',
        reconnectPolicy: 'none',
    },
    reconnect: {
        state: 'reconnect',
        tone: 'error',
        serviceCardStatusType: 'error',
        icon: ICONS.system.key,
        pillLabel: 'Reauth',
        label: SERVICE_CONNECTION_LABELS.reconnect,
        detail: 'Reconnect required to use this account',
        reconnectPolicy: 'primary',
    },
    blocked: {
        state: 'blocked',
        tone: 'error',
        serviceCardStatusType: 'error',
        icon: ICONS.status.accountBlocked,
        pillLabel: 'Blocked',
        label: SERVICE_CONNECTION_LABELS.blocked,
        detail: 'Contact provider support. Reconnecting does not lift a block; once they lift it, reconnect so Syncify can check again.',
        reconnectPolicy: 'secondary',
    },
    disconnected: {
        state: 'disconnected',
        tone: 'neutral',
        serviceCardStatusType: 'warning',
        icon: ICONS.sync.unlinked,
        pillLabel: 'Not connected',
        label: SERVICE_CONNECTION_LABELS.disconnected,
        detail: 'Not connected',
        reconnectPolicy: 'none',
    },
}

export function serviceConnectionState(status: ServiceConnectionInput | null | undefined): ServiceConnectionState {
    if (!status) return 'disconnected'
    if (isAccountBlocked(status)) return 'blocked'
    if (isAccountChecking(status)) return 'checking'
    if (status.credentials_invalid) return 'reconnect'
    return status.connected ? 'connected' : 'disconnected'
}

export function serviceConnectionDescriptor(status: ServiceConnectionInput | null | undefined): ServiceConnectionDescriptor {
    return SERVICE_CONNECTION_DESCRIPTORS[serviceConnectionState(status)]
}

export function serviceConnectionLabel(status: ServiceConnectionInput | null | undefined): string {
    return SERVICE_CONNECTION_LABELS[serviceConnectionState(status)]
}

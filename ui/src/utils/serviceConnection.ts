/**
 * C-28: un solo vocabulario para el estado de conexión de un servicio. Una
 * cuenta con credenciales vencidas no cuenta como conectada en ninguna vista.
 */
export type ServiceConnectionState = 'connected' | 'reconnect' | 'disconnected'

export interface ServiceConnectionInput {
    connected?: boolean | null
    credentials_invalid?: boolean | null
}

export const SERVICE_CONNECTION_LABELS: Readonly<Record<ServiceConnectionState, string>> = {
    connected: 'Connected',
    reconnect: 'Reconnect required',
    disconnected: 'Not connected',
}

export function serviceConnectionState(status: ServiceConnectionInput | null | undefined): ServiceConnectionState {
    if (!status) return 'disconnected'
    if (status.credentials_invalid) return 'reconnect'
    return status.connected ? 'connected' : 'disconnected'
}

export function serviceConnectionLabel(status: ServiceConnectionInput | null | undefined): string {
    return SERVICE_CONNECTION_LABELS[serviceConnectionState(status)]
}

import { describe, it, expect } from 'vitest'
import {
    heldAccountNotice,
    SERVICE_CONNECTION_DESCRIPTORS,
    serviceConnectionDescriptor,
    serviceConnectionLabel,
    serviceConnectionState,
    type ServiceConnectionState,
} from '@/utils/serviceConnection'

describe('serviceConnectionState (C-28)', () => {
    it('una cuenta con credenciales vencidas pide reconectar aunque diga connected', () => {
        expect(serviceConnectionState({ connected: true, credentials_invalid: true })).toBe('reconnect')
        expect(serviceConnectionLabel({ connected: true, credentials_invalid: true })).toBe('Reconnect required')
    })

    it('conectado y sin conexión', () => {
        expect(serviceConnectionLabel({ connected: true })).toBe('Connected')
        expect(serviceConnectionLabel({ connected: false })).toBe('Not connected')
        expect(serviceConnectionLabel(null)).toBe('Not connected')
    })

    it('maps all five connection states to canonical tone, icon, labels, detail, and reconnect policy', () => {
        const cases: Array<{
            input: Parameters<typeof serviceConnectionDescriptor>[0]
            state: ServiceConnectionState
            tone: 'ok' | 'warn' | 'error' | 'neutral'
            serviceCardStatusType: 'success' | 'warning' | 'error'
            icon: string
            pillLabel: string
            label: string
            reconnectPolicy: 'none' | 'primary' | 'secondary'
        }> = [
            {
                input: { connected: true, credentials_invalid: false },
                state: 'connected',
                tone: 'ok',
                serviceCardStatusType: 'success',
                icon: 'check_circle',
                pillLabel: 'Connected',
                label: 'Connected',
                reconnectPolicy: 'none',
            },
            {
                input: { connected: true, credentials_invalid: true, invalid_reason: 'check_pending' },
                state: 'checking',
                tone: 'warn',
                serviceCardStatusType: 'warning',
                icon: 'hourglass_top',
                pillLabel: 'Checking',
                label: 'Checking account',
                reconnectPolicy: 'none',
            },
            {
                input: { connected: true, credentials_invalid: true, invalid_reason: null },
                state: 'reconnect',
                tone: 'error',
                serviceCardStatusType: 'error',
                icon: 'key',
                pillLabel: 'Reauth',
                label: 'Reconnect required',
                reconnectPolicy: 'primary',
            },
            {
                input: { connected: true, credentials_invalid: true, invalid_reason: 'account_blocked' },
                state: 'blocked',
                tone: 'error',
                serviceCardStatusType: 'error',
                icon: 'block',
                pillLabel: 'Blocked',
                label: 'Account blocked',
                reconnectPolicy: 'secondary',
            },
            {
                input: { connected: false, credentials_invalid: false },
                state: 'disconnected',
                tone: 'neutral',
                serviceCardStatusType: 'warning',
                icon: 'link_off',
                pillLabel: 'Not connected',
                label: 'Not connected',
                reconnectPolicy: 'none',
            },
        ]

        for (const c of cases) {
            const desc = serviceConnectionDescriptor(c.input)
            expect(desc).toBe(SERVICE_CONNECTION_DESCRIPTORS[c.state])
            expect(desc.state).toBe(c.state)
            expect(desc.tone).toBe(c.tone)
            expect(desc.serviceCardStatusType).toBe(c.serviceCardStatusType)
            expect(desc.icon).toBe(c.icon)
            expect(desc.pillLabel).toBe(c.pillLabel)
            expect(desc.label).toBe(c.label)
            expect(desc.reconnectPolicy).toBe(c.reconnectPolicy)
            expect(desc.detail.length).toBeGreaterThan(0)
        }
    })

    it('provides consistent heldAccountNotice guidance for blocked and checking accounts', () => {
        const blocked = heldAccountNotice({ invalidReason: 'account_blocked' }, 'Tidal')
        expect(blocked).toEqual({
            badge: 'Account blocked',
            title: 'Tidal blocked this account',
            detail: 'Contact Tidal support. Reconnecting does not lift a block; once they lift it, reconnect so Syncify can check again.',
        })

        const checking = heldAccountNotice({ invalid_reason: 'check_pending' }, 'Qobuz')
        expect(checking).toEqual({
            badge: 'Checking account',
            title: 'Checking your Qobuz account',
            detail: 'Syncify could not check it yet and will retry on its own.',
        })

        expect(heldAccountNotice({ invalid_reason: null }, 'Spotify')).toBeNull()
    })
})

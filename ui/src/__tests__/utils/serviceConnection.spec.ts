import { describe, it, expect } from 'vitest'
import { serviceConnectionState, serviceConnectionLabel } from '@/utils/serviceConnection'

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
})

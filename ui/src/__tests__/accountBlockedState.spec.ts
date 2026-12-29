import { describe, it, expect } from 'vitest'
import { serviceConnectionLabel, serviceConnectionState } from '@/utils/serviceConnection'
import { toDownloadRow } from '@/utils/downloadRow'

const queued = {
    id: 1,
    track_id: 1,
    status: 'queued',
    service_name: 'qobuz',
    blocked_reason: 'account_blocked',
} as unknown as Parameters<typeof toDownloadRow>[0]

describe('a provider-blocked account', () => {
    it('is not presented as something reconnecting fixes', () => {
        for (const status of [
            { credentials_invalid: true, invalid_reason: 'account_blocked' },
            { credentials_invalid: true, invalidReason: 'account_blocked' },
        ]) {
            expect(serviceConnectionState(status)).toBe('blocked')
            expect(serviceConnectionLabel(status)).not.toBe(serviceConnectionLabel({ credentials_invalid: true }))
        }
    })

    it('stops the queued row and points to the provider, with no reconnect cause', () => {
        const row = toDownloadRow(queued, 'queued', { paused: false } as Parameters<typeof toDownloadRow>[2])

        expect(row.blocked).toBe('account_blocked')
        expect(row.note).toMatch(/blocked your account/)
        expect(row.note).not.toMatch(/reconnect|sign-in/i)
    })
})

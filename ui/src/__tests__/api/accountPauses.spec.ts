/**
 * Account pause/reauth API (87b, #449).
 *
 * The wrappers are the only door to `get_account_pauses` and
 * `reauthenticate_account`. The payload distinguishes a rejected credential
 * from a provider/network outage and never invents a reason or a retry instant.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getAccountPauses, reauthenticateAccount } from '@/api/accounts'
import { mockInvoke, resetMocks } from '../setup'

describe('getAccountPauses (#449)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
    })

    it('parses the pause of each account with its reason and retry', async () => {
        const rows = [
            {
                account_id: 7,
                service: 'qobuz',
                paused: true,
                reason: 'invalid_credentials',
                failure: 'auth_expired',
                retry_at: null,
            },
            {
                account_id: 8,
                service: 'tidal',
                paused: false,
                reason: 'provider_unavailable',
                failure: 'provider_unavailable',
                retry_at: '2026-11-29T12:30:00Z',
            },
        ]
        const calls: Array<[string, Record<string, unknown> | undefined]> = []
        mockInvoke((command, args) => {
            calls.push([command, args])
            return rows
        })

        const pauses = await getAccountPauses()

        expect(calls).toEqual([['get_account_pauses', undefined]])
        expect(pauses).toEqual(rows)
        expect(pauses[0].paused).toBe(true)
        expect(pauses[1].retry_at).toBe('2026-11-29T12:30:00Z')
    })

    it('drops rows without an id and never invents a reason', async () => {
        mockInvoke(() => [
            { service: 'qobuz', paused: true, reason: 'invalid_credentials' },
            { account_id: 9, service: 'qobuz', paused: true, reason: 'lapsed' },
            { account_id: 10, service: 'tidal', paused: 'yes', reason: null },
            null,
        ])

        const pauses = await getAccountPauses()

        expect(pauses).toHaveLength(2)
        expect(pauses[0]).toEqual({
            account_id: 9,
            service: 'qobuz',
            paused: true,
            reason: null,
            failure: null,
            retry_at: null,
        })
        expect(pauses[1].paused).toBe(false)
        expect(pauses[1].reason).toBeNull()
    })
})

describe('reauthenticateAccount (#449)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
    })

    it('targets ONE account and returns the attempt the view listens to', async () => {
        const calls: Array<[string, Record<string, unknown> | undefined]> = []
        mockInvoke((command, args) => {
            calls.push([command, args])
            return { service: 'qobuz', profile_key: 'pk-reauth', account_id: 42 }
        })

        const started = await reauthenticateAccount(42)

        expect(calls).toEqual([['reauthenticate_account', { accountId: 42 }]])
        expect(started.profile_key).toBe('pk-reauth')
        expect(started.service).toBe('qobuz')
    })
})

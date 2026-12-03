/**
 * Subscription validity API (90c, #445).
 *
 * The wrapper is the only door to `get_accounts_subscription_validity`. It
 * normalizes the additive payload without turning absent data into a date or a
 * status the backend did not report.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getAccountsSubscriptionValidity } from '@/api/accounts'
import { mockInvoke, resetMocks } from '../setup'

describe('getAccountsSubscriptionValidity (#445)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
    })

    it('parses status, validity and routing per account', async () => {
        const rows = [
            {
                account_id: 7,
                status: 'active',
                valid_until: '2999-01-01T00:00:00Z',
                checked_at: '2026-11-29T10:00:00Z',
                plan: 'premium',
                routes_downloads: true,
            },
            {
                account_id: 8,
                status: 'expired',
                valid_until: null,
                checked_at: null,
                plan: null,
                routes_downloads: false,
            },
        ]
        const calls: Array<[string, Record<string, unknown> | undefined]> = []
        mockInvoke((command, args) => {
            calls.push([command, args])
            return rows
        })

        const validity = await getAccountsSubscriptionValidity()

        expect(calls).toEqual([['get_accounts_subscription_validity', undefined]])
        expect(validity).toEqual(rows)
        expect(validity[0].plan).toBe('premium')
        expect(validity[1].valid_until).toBeNull()
        expect(validity[1].checked_at).toBeNull()
        expect(validity[1].plan).toBeNull()
    })

    it('keeps absence as null and drops rows without the routing decision', async () => {
        mockInvoke(() => [
            { account_id: 9, status: 'unknown' },
            { account_id: 10, status: 'active', optional: null },
            { account_id: 11, status: 'active', routes_downloads: true, valid_until: null },
            null,
            { status: 'active', routes_downloads: true },
        ])

        const validity = await getAccountsSubscriptionValidity()

        expect(validity).toEqual([
            {
                account_id: 11,
                status: 'active',
                valid_until: null,
                checked_at: null,
                plan: null,
                routes_downloads: true,
            },
        ])
    })

    it('coerces an unknown status to unknown and never invents one', async () => {
        mockInvoke(() => [
            { account_id: 12, status: 'lapsed', routes_downloads: true },
        ])

        const [row] = await getAccountsSubscriptionValidity()

        expect(row.status).toBe('unknown')
        expect(row.valid_until).toBeNull()
        expect(row.checked_at).toBeNull()
        expect(row.plan).toBeNull()
    })

    it('returns an empty list when the backend omits the array', async () => {
        mockInvoke(() => ({ accounts: [] }))
        await expect(getAccountsSubscriptionValidity()).resolves.toEqual([])
    })
})

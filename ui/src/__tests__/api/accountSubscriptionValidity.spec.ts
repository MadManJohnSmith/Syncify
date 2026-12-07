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

})

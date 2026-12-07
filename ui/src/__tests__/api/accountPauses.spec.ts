/**
 * Account pause/reauth API (87b, #449).
 *
 * The wrappers are the only door to `get_account_pauses` and
 * `reauthenticate_account`. The payload distinguishes a rejected credential
 * from a provider/network outage and never invents a reason or a retry instant.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getAccountPauses } from '@/api/accounts'
import { mockInvoke, resetMocks } from '../setup'

describe('getAccountPauses (#449)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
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

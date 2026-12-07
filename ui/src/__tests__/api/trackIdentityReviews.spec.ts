import { beforeEach, describe, expect, it, vi } from 'vitest'
import { resolveTrackIdentityReview } from '@/api/trackIdentityReviews'

vi.mock('@/api/tauri', () => ({
    invokeCommand: vi.fn(),
}))

import { invokeCommand } from '@/api/tauri'

describe('trackIdentityReviews API (#383)', () => {
    beforeEach(() => {
        vi.clearAllMocks()
    })

    it('rejects a merge without a canonical track before invoking the backend', async () => {
        await expect(resolveTrackIdentityReview(7, 'merged')).rejects.toThrow(
            'A merge needs the canonical track to keep',
        )
        expect(invokeCommand).not.toHaveBeenCalled()
    })
})

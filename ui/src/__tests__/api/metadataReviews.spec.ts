import { beforeEach, describe, expect, it, vi } from 'vitest'
import { resolveMetadataReviews } from '@/api/metadataReviews'

vi.mock('@/api/tauri', () => ({
    invokeCommand: vi.fn(),
}))

import { invokeCommand } from '@/api/tauri'

describe('metadataReviews API (#437)', () => {
    beforeEach(() => {
        vi.clearAllMocks()
    })

    it('sends decisions as camelCase and normalizes the trace', async () => {
        vi.mocked(invokeCommand).mockResolvedValueOnce([
            {
                id: 4,
                track_id: 21,
                field: 'artist',
                status: 'resolved_provider',
                resolved_value: 'Provider Artist',
            },
            null,
        ])

        const resolved = await resolveMetadataReviews([
            { review_id: 4, resolution: 'accept_provider' },
        ])

        expect(invokeCommand).toHaveBeenCalledWith('resolve_metadata_reviews', {
            decisions: [{ reviewId: 4, resolution: 'accept_provider' }],
        })
        expect(resolved).toEqual([
            {
                id: 4,
                track_id: 21,
                field: 'artist',
                status: 'resolved_provider',
                resolved_value: 'Provider Artist',
            },
        ])
    })

    it('does not call the backend for an empty batch', async () => {
        await expect(resolveMetadataReviews([])).resolves.toEqual([])
        expect(invokeCommand).not.toHaveBeenCalled()
    })
})

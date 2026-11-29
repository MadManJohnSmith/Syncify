import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
    listMetadataReviews,
    resolveMetadataReviews,
} from '@/api/metadataReviews'

vi.mock('@/api/tauri', () => ({
    invokeCommand: vi.fn(),
}))

import { invokeCommand } from '@/api/tauri'

const rawReview = {
    id: 4,
    track_id: 21,
    field: 'artist',
    service_id: 2,
    service_name: 'deezer',
    account_id: null,
    account_name: null,
    service_track_id: 'dz-item-4',
    local_value: 'Local Artist',
    provider_value: 'Provider Artist',
    status: 'pending',
    resolved_value: null,
    created_at: '2026-11-28 10:00:00',
    updated_at: '2026-11-28 10:00:00',
    resolved_at: null,
}

describe('metadataReviews API (#437)', () => {
    beforeEach(() => {
        vi.clearAllMocks()
    })

    it('lists reviews through the registered command and keeps absent fields absent', async () => {
        vi.mocked(invokeCommand).mockResolvedValueOnce([
            rawReview,
            { id: 5, track_id: 22, field: 'year', service_name: 'qobuz' },
            null,
            { track_id: 23 },
        ])

        const reviews = await listMetadataReviews()

        expect(invokeCommand).toHaveBeenCalledWith('list_metadata_reviews', {
            status: 'pending',
            trackId: null,
        })
        expect(reviews).toHaveLength(2)
        expect(reviews[0]).toMatchObject({
            id: 4,
            track_id: 21,
            field: 'artist',
            service_name: 'deezer',
            account_id: null,
            account_name: null,
            local_value: 'Local Artist',
            provider_value: 'Provider Artist',
            status: 'pending',
            resolved_value: null,
            resolved_at: null,
        })
        expect(reviews[1]).toMatchObject({
            id: 5,
            account_id: null,
            account_name: null,
            local_value: '',
            provider_value: '',
            resolved_value: null,
            resolved_at: null,
        })
    })

    it('passes the closed filter and the track scope to the command', async () => {
        vi.mocked(invokeCommand).mockResolvedValueOnce([])

        await expect(listMetadataReviews('closed', 77)).resolves.toEqual([])
        expect(invokeCommand).toHaveBeenCalledWith('list_metadata_reviews', {
            status: 'closed',
            trackId: 77,
        })
    })

    it('returns an empty list when the backend omits the array', async () => {
        vi.mocked(invokeCommand).mockResolvedValueOnce({ reviews: [] })
        await expect(listMetadataReviews()).resolves.toEqual([])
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

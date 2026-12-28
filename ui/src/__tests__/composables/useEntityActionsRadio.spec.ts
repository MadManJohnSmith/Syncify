import { describe, it, expect, vi, beforeEach } from 'vitest'

const { invokeMock } = vi.hoisted(() => ({
    invokeMock: vi.fn().mockResolvedValue([]),
}))

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('../../api/tauri', () => ({ invokeCommand: invokeMock }))

import { useEntityActions } from '../../composables/useEntityActions'
import { recordFavorite } from '../../composables/favoriteState'

beforeEach(() => {
    invokeMock.mockReset()
    invokeMock.mockResolvedValue([])
})

describe('useEntityActions: Start Radio', () => {
    it('solo se ofrece para pistas de la biblioteca', () => {
        const { trackHandlers } = useEntityActions()
        expect(trackHandlers({ id: 7, title: 'Song', artist: 'X' }).startRadio).toBeTypeOf('function')
        expect(trackHandlers({ id: 0, title: 'Provider', artist: 'X' }).startRadio).toBeUndefined()
    })
})

describe('useEntityActions: favoritos (C-39)', () => {
    it('álbum y artista entregan el estado real al menú', () => {
        const { albumHandlers, artistHandlers } = useEntityActions()
        recordFavorite('album', 3, true)
        recordFavorite('artist', 4, false)
        expect(albumHandlers({ id: 3 }).isFavorite).toBe(true)
        expect(artistHandlers({ id: 4, name: 'X' }).isFavorite).toBe(false)
    })
})

describe('useEntityActions: single-query artist actions', () => {
    it('artistHandlers.play uses get_artist_queue_tracks without paginated loops', async () => {
        invokeMock.mockImplementation(async (cmd: string) => {
            if (cmd === 'get_artist_queue_tracks') {
                return [
                    {
                        id: 501,
                        title: 'Track 1',
                        display_title: null,
                        artist_name: 'Artist X',
                        artist_id: 42,
                        album_name: 'Album 1',
                        album_id: 10,
                        cover_art_url: null,
                        duration_ms: 180000,
                        quality: null,
                        explicit: false,
                    },
                ]
            }
            return []
        })

        const { artistHandlers } = useEntityActions()
        await artistHandlers({ id: 42, name: 'Artist X' }).play?.()

        const cmds = invokeMock.mock.calls.map(([cmd]) => cmd)
        expect(cmds).toContain('get_artist_queue_tracks')
        expect(cmds).not.toContain('query_library_artist_tracks')
    })

    it('artistHandlers.download uses get_artist_track_ids without paginated loops', async () => {
        invokeMock.mockImplementation(async (cmd: string) => {
            if (cmd === 'get_artist_track_ids') return [501, 502]
            if (cmd === 'enqueue_downloads') {
                return { job_id: 1, enqueued: 2, skipped_existing: 0, skipped_active: 0 }
            }
            return []
        })

        const { artistHandlers } = useEntityActions()
        await artistHandlers({ id: 42, name: 'Artist X' }).download?.()

        const cmds = invokeMock.mock.calls.map(([cmd]) => cmd)
        expect(cmds).toContain('get_artist_track_ids')
        expect(cmds).toContain('enqueue_downloads')
        expect(cmds).not.toContain('query_library_artist_tracks')
    })
})

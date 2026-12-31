import { describe, it, expect, vi, beforeEach } from 'vitest'

const { invokeMock } = vi.hoisted(() => ({
    invokeMock: vi.fn().mockResolvedValue([]),
}))

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('../../api/tauri', () => ({ invokeCommand: invokeMock }))
vi.mock('../../api/player', async (importOriginal) =>
    (await import('../mocks/playerApi')).stubPlayerApi(await importOriginal()))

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

describe('useEntityActions: batch album queue', () => {
    it('albumHandlers.addToPlayQueue invokes enqueueMany with all album tracks in one batch', async () => {
        const playerApi = await import('../../api/player')
        const engine = vi.mocked(playerApi)
        engine.playerLoadTrack.mockResolvedValue({ seq: 1, durationSec: 180, stream: null })
        engine.onPlayerTick.mockResolvedValue(() => {})
        engine.onPlayerStreamState.mockResolvedValue(() => {})
        engine.onPlayerEnded.mockResolvedValue(() => {})
        engine.onPlayerAdvanced.mockResolvedValue(() => {})
        engine.onPlayerAdvanceFailed.mockResolvedValue(() => {})
        engine.onPlayerQueueEnded.mockResolvedValue(() => {})
        engine.onPlayerQueueEntryChanged.mockResolvedValue(() => {})

        invokeMock.mockImplementation((cmd: string) => {
            if (cmd === 'get_album') {
                return Promise.resolve({
                    id: 9,
                    title: 'Test Album',
                    artist_name: 'Test Artist',
                    cover_art_url: null,
                    tracks: [
                        { id: 101, title: 'One', artist_name: 'Test Artist' },
                        { id: 102, title: 'Two', artist_name: 'Test Artist' },
                        { id: 103, title: 'Three', artist_name: 'Test Artist' },
                    ],
                })
            }
            if (cmd === 'playback_queue_enqueue') {
                return Promise.resolve(['be-102', 'be-103'])
            }
            return Promise.resolve(undefined)
        })

        const { albumHandlers } = useEntityActions()
        await albumHandlers({ id: 9 }).addToPlayQueue?.()

        const enqueueCalls = invokeMock.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue')
        expect(enqueueCalls).toHaveLength(1)
        expect(enqueueCalls[0][1]).toEqual({ trackIds: [102, 103], atFront: false })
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

    it('trackHandlers.downloadFrom delegates provider-specific options through useDownloadEnqueue', async () => {
        invokeMock.mockImplementation(async (cmd: string) => {
            if (cmd === 'enqueue_downloads') {
                return { jobId: 2, selected: 1, enqueued: 1, deduplicated: 0, skipped: 0, skipReasons: [], tracks: [] }
            }
            return []
        })

        const { trackHandlers } = useEntityActions()
        await trackHandlers({ id: 77, title: 'Wave', artist: 'X' }).downloadFrom?.('tidal', 'LOSSLESS')

        const enqueueCall = invokeMock.mock.calls.find(([cmd]) => cmd === 'enqueue_downloads')
        expect(enqueueCall).toBeDefined()
        expect(enqueueCall?.[1]).toEqual({
            request: {
                target: 'tracks',
                trackIds: [77],
                serviceName: 'tidal',
                qualityPreference: 'lossless',
                allowFallback: false,
            },
        })
    })
})

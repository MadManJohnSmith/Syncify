import { describe, it, expect, vi } from 'vitest'

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('../../api/tauri', () => ({ invokeCommand: vi.fn().mockResolvedValue([]) }))
vi.mock('../../api/player', async (importOriginal) =>
    (await import('../mocks/playerApi')).stubPlayerApi(await importOriginal()))

import { useEntityActions } from '../../composables/useEntityActions'
import { recordFavorite } from '../../composables/favoriteState'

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
        const { invokeCommand } = await import('../../api/tauri')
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

        const mockInvoke = vi.mocked(invokeCommand)
        mockInvoke.mockReset()
        mockInvoke.mockImplementation((cmd: string) => {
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

        const enqueueCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue')
        expect(enqueueCalls).toHaveLength(1)
        expect(enqueueCalls[0][1]).toEqual({ trackIds: [102, 103], atFront: false })
    })
})

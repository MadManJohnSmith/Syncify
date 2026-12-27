import { describe, it, expect, vi } from 'vitest'

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('../../api/tauri', () => ({ invokeCommand: vi.fn().mockResolvedValue([]) }))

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

import { describe, it, expect, vi } from 'vitest'

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('../../api/tauri', () => ({ invokeCommand: vi.fn().mockResolvedValue([]) }))

import { useEntityActions } from '../../composables/useEntityActions'

describe('useEntityActions: Start Radio', () => {
    it('solo se ofrece para pistas de la biblioteca', () => {
        const { trackHandlers } = useEntityActions()
        expect(trackHandlers({ id: 7, title: 'Song', artist: 'X' }).startRadio).toBeTypeOf('function')
        expect(trackHandlers({ id: 0, title: 'Provider', artist: 'X' }).startRadio).toBeUndefined()
    })
})

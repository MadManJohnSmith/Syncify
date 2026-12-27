import { describe, it, expect } from 'vitest'
import { playFailureToast } from '@/utils/playFailure'
import { TauriError } from '@/api/tauri'

describe('playFailureToast (C-44)', () => {
    it('sin fuente reproducible habla de los proveedores conectados y de reconectar', () => {
        const t = playFailureToast('Song', new Error('NoPlayableSource: nothing'))
        expect(t.title).toBe('Could not play "Song"')
        expect(t.detail.startsWith('NoPlayableSource: nothing')).toBe(true)
        expect(t.detail).toMatch(/connected providers/)
        expect(t.detail).toMatch(/reconnect it in Accounts/)
    })
    it('resolves typed TauriError with NO_PLAYABLE_SOURCE from the frontend catalog', () => {
        const err = new TauriError(
            'No playable source is available for this track.',
            'player_load_track',
            undefined,
            'NO_PLAYABLE_SOURCE',
        )
        const t = playFailureToast('Song', err)
        expect(t.title).toBe('Could not play "Song"')
        expect(t.detail).toContain('No playable source is available for this track.')
        expect(t.detail).toMatch(/connected providers/)
    })
    it('con archivo local no añade pista', () => {
        expect(playFailureToast('Song', 'boom', true).detail).toBe('boom')
    })
    it('si la vista no sabe si hay archivo, no afirma que no está descargada', () => {
        expect(playFailureToast('Song', 'boom').detail).toBe('boom')
    })
    it('si consta que no hay archivo, lo dice', () => {
        expect(playFailureToast('Song', 'boom', false).detail).toMatch(/not downloaded/)
    })
})

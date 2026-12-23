import { describe, it, expect } from 'vitest'
import { playFailureToast } from '@/utils/playFailure'

describe('playFailureToast (C-44)', () => {
    it('sin fuente reproducible dice que descargar fallaría igual', () => {
        const t = playFailureToast('Song', new Error('NoPlayableSource: nothing'))
        expect(t.title).toBe('Could not play "Song"')
        expect(t.detail.startsWith('NoPlayableSource: nothing')).toBe(true)
        expect(t.detail.endsWith('downloading it would fail the same way.')).toBe(true)
    })
    it('con archivo local no añade pista', () => {
        expect(playFailureToast('Song', 'boom', true).detail).toBe('boom')
    })
})

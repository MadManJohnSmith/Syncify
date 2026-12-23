import { describe, it, expect } from 'vitest'
import { formatAlbumTrackCount } from '@/utils/albumTrackCount'

describe('formatAlbumTrackCount (C-16, C-18)', () => {
    it('muestra los dos números cuando difieren', () => {
        expect(formatAlbumTrackCount(8, 12)).toBe('8 of 12 tracks')
    })
    it('un número cuando coinciden o no hay total declarado', () => {
        expect(formatAlbumTrackCount(12, 12)).toBe('12 tracks')
        expect(formatAlbumTrackCount(1, null)).toBe('1 track')
    })
    it('un álbum sin lista de pistas no dice «0 tracks»', () => {
        expect(formatAlbumTrackCount(0, 10, true)).toBe('Tracklist not expanded · 10 tracks')
        expect(formatAlbumTrackCount(0, null, true)).toBe('Tracklist not expanded')
    })
})

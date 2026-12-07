/**
 * lyricsType.spec.ts — tipo de letra real de la Versión activa.
 *
 * El tipo no puede inventarse: cada señal de la versión activa se traduce al
 * vocabulario canónico, y la ausencia de versión es `unknown`, no `none`.
 */
import { describe, it, expect } from 'vitest';
import { deriveActiveLyricsType } from '@/utils/lyricsType';

describe('deriveActiveLyricsType', () => {
    it('line es timed y el formato no participa', () => {
        expect(deriveActiveLyricsType({ syncLevel: 'line' })).toBe('timed');
        // Aunque la proyección de biblioteca diga otra cosa, el Nivel manda.
        expect(deriveActiveLyricsType({ syncLevel: 'line', lyricsType: 'synced' })).toBe('timed');
    });

    it('sin versión activa devuelve unknown, nunca un valor inventado', () => {
        expect(deriveActiveLyricsType({})).toBe('unknown');
        expect(deriveActiveLyricsType({ syncLevel: null, lyricsType: null })).toBe('unknown');
        expect(deriveActiveLyricsType({ lyricsType: 'none' })).toBe('unknown');
        expect(deriveActiveLyricsType({ lyricsType: 'something_else' })).toBe('unknown');
    });
});

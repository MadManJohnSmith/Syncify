/**
 * lyricsType.spec.ts — tipo de letra real de la Versión activa.
 *
 * El tipo no puede inventarse: cada señal de la versión activa se traduce al
 * vocabulario canónico, y la ausencia de versión es `unknown`, no `none`.
 */
import { describe, it, expect } from 'vitest';
import { deriveActiveLyricsType, lyricsTypeLabel } from '@/utils/lyricsType';

describe('deriveActiveLyricsType', () => {
    it.each(['syllable', 'word', 'SYLLABLE', ' Word '])(
        'un Nivel de sincronía %s es synced',
        (syncLevel) => {
            expect(deriveActiveLyricsType({ syncLevel })).toBe('synced');
        },
    );

    it('line es timed y el formato no participa', () => {
        expect(deriveActiveLyricsType({ syncLevel: 'line' })).toBe('timed');
        // Aunque la proyección de biblioteca diga otra cosa, el Nivel manda.
        expect(deriveActiveLyricsType({ syncLevel: 'line', lyricsType: 'synced' })).toBe('timed');
    });

    it('none con contenido es plain y sin contenido queda unknown', () => {
        expect(deriveActiveLyricsType({ syncLevel: 'none', hasContent: true })).toBe('plain');
        expect(deriveActiveLyricsType({ syncLevel: 'none', hasContent: false })).toBe('unknown');
        expect(deriveActiveLyricsType({ syncLevel: 'none' })).toBe('unknown');
    });

    it('sin sync_level usa el lyrics_type ya derivado por la biblioteca', () => {
        expect(deriveActiveLyricsType({ lyricsType: 'synced' })).toBe('synced');
        expect(deriveActiveLyricsType({ lyricsType: 'timed' })).toBe('timed');
        expect(deriveActiveLyricsType({ lyricsType: 'plain' })).toBe('plain');
        expect(deriveActiveLyricsType({ lyricsType: 'unsynced' })).toBe('plain');
    });

    it('sin versión activa devuelve unknown, nunca un valor inventado', () => {
        expect(deriveActiveLyricsType({})).toBe('unknown');
        expect(deriveActiveLyricsType({ syncLevel: null, lyricsType: null })).toBe('unknown');
        expect(deriveActiveLyricsType({ lyricsType: 'none' })).toBe('unknown');
        expect(deriveActiveLyricsType({ lyricsType: 'something_else' })).toBe('unknown');
    });
});

describe('lyricsTypeLabel', () => {
    it('etiqueta cada tipo con su nombre canónico', () => {
        expect(lyricsTypeLabel('synced')).toBe('Synced');
        expect(lyricsTypeLabel('timed')).toBe('Timed');
        expect(lyricsTypeLabel('plain')).toBe('Plain');
        expect(lyricsTypeLabel('unknown')).toBe('Unknown');
    });
});

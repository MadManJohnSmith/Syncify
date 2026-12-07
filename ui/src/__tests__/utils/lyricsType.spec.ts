/**
 * lyricsType.spec.ts — tipo de letra real de la Versión activa.
 *
 * El tipo no puede inventarse: cada señal de la versión activa se traduce al
 * vocabulario canónico, y la ausencia de versión es `unknown`, no `none`.
 */
import { describe, it, expect } from 'vitest';
import { deriveActiveLyricsType } from '@/utils/lyricsType';

describe('deriveActiveLyricsType', () => {
    const cases: Array<[Parameters<typeof deriveActiveLyricsType>[0], string]> = [
        // line es timed; aunque la proyección de biblioteca diga otra cosa, el Nivel manda.
        [{ syncLevel: 'line' }, 'timed'],
        [{ syncLevel: 'line', lyricsType: 'synced' }, 'timed'],
        // Sin versión activa: unknown, nunca un valor inventado.
        [{}, 'unknown'],
        [{ syncLevel: null, lyricsType: null }, 'unknown'],
        [{ lyricsType: 'none' }, 'unknown'],
        [{ lyricsType: 'something_else' }, 'unknown'],
    ];

    it.each(cases)('deriveActiveLyricsType(%o) es %s', (input, expected) => {
        expect(deriveActiveLyricsType(input)).toBe(expected);
    });
});

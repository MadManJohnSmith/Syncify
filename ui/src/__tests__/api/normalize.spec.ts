import { describe, it, expect } from 'vitest';
import {
    asCount,
    asNumberArray,
    asStringArray,
    normalizeImportResult,
    normalizeQualityPreference,
    nullableNumber,
    nullableString,
    optionalString,
} from '@/api/normalize';
import {
    libraryApi,
    normalizeQualityPreference as libraryNormalizeQualityPreference,
} from '@/api/library';

describe('normalizeQualityPreference', () => {
    it.each([
        ['hires', 'hires'],
        ['hi_res', 'hires'],
        ['hi-res', 'hires'],
        ['HI_RES', 'hires'],
        ['HI_RES_LOSSLESS', 'hires'],
        ['hires_lossless', 'hires'],
        ['24-96', 'hires'],
        ['24-192', 'hires'],
        ['lossless', 'lossless'],
        ['LOSSLESS', 'lossless'],
        ['16-44', 'lossless'],
        ['cd', 'lossless'],
        ['flac', 'lossless'],
        ['high', 'high'],
        ['HIGH', 'high'],
        ['320', 'high'],
        ['320kbps', 'high'],
        ['aac', 'high'],
        ['mp3', 'high'],
        ['any', 'any'],
        ['ANY', 'any'],
        ['best', 'any'],
        ['auto', 'any'],
    ])('maps %s to %s', (input, expected) => {
        expect(normalizeQualityPreference(input)).toBe(expected);
    });

    it('trims whitespace and matches case-insensitively', () => {
        expect(normalizeQualityPreference('  Hi-Res  ')).toBe('hires');
        expect(normalizeQualityPreference('  FlAc ')).toBe('lossless');
        expect(normalizeQualityPreference(' 320KBPS ')).toBe('high');
        expect(normalizeQualityPreference('\tAUTO\n')).toBe('any');
    });

    it.each([
        undefined,
        null,
        '',
        '   ',
        'unknown',
        'ultra',
        'toString',
        'constructor',
    ])('returns undefined for absent or unknown value (%s) per D-30', (input) => {
        expect(normalizeQualityPreference(input)).toBeUndefined();
    });

    it('is re-exported by library.ts as both named and default property', () => {
        expect(libraryNormalizeQualityPreference).toBe(normalizeQualityPreference);
        expect(libraryApi.normalizeQualityPreference).toBe(normalizeQualityPreference);
    });
});

describe('normalizeImportResult', () => {
    it('normalizes valid payloads', () => {
        expect(
            normalizeImportResult({
                imported: 12,
                skipped: 3,
                errors: ['track 1 failed', 'track 2 failed'],
            }),
        ).toEqual({
            imported: 12,
            skipped: 3,
            errors: ['track 1 failed', 'track 2 failed'],
        });
    });

    it.each([null, undefined, 'bad', 42, []])(
        'defaults missing fields for non-record payload (%s)',
        (payload) => {
            expect(normalizeImportResult(payload)).toEqual({
                imported: 0,
                skipped: 0,
                errors: [],
            });
        },
    );

    it('coerces non-finite counts to 0 and filters non-string errors', () => {
        expect(
            normalizeImportResult({
                imported: Number.NaN,
                skipped: Number.POSITIVE_INFINITY,
                errors: ['valid', 123, null, undefined, 'also valid'],
            }),
        ).toEqual({
            imported: 0,
            skipped: 0,
            errors: ['valid', 'also valid'],
        });

        expect(
            normalizeImportResult({
                imported: 5,
                skipped: 1,
                errors: 'not-an-array',
            }),
        ).toEqual({
            imported: 5,
            skipped: 1,
            errors: [],
        });
    });
});

describe('nullableString vs optionalString', () => {
    it('preserves empty strings in nullableString while optionalString returns null', () => {
        expect(nullableString('')).toBe('');
        expect(optionalString('')).toBeNull();
    });

    it('returns non-empty strings unchanged', () => {
        expect(nullableString('hello')).toBe('hello');
        expect(optionalString('hello')).toBe('hello');
    });

    it.each([null, undefined, 0, 42, false, {}, []])(
        'returns null for non-string input (%s)',
        (input) => {
            expect(nullableString(input)).toBeNull();
        },
    );
});

describe('nullableNumber', () => {
    it('returns finite numbers including 0 and negatives', () => {
        expect(nullableNumber(0)).toBe(0);
        expect(nullableNumber(42)).toBe(42);
        expect(nullableNumber(-7.5)).toBe(-7.5);
    });

    it.each([
        Number.NaN,
        Number.POSITIVE_INFINITY,
        Number.NEGATIVE_INFINITY,
        '42',
        null,
        undefined,
        true,
        {},
        [],
    ])('returns null for non-finite or non-number input (%s)', (input) => {
        expect(nullableNumber(input)).toBeNull();
    });
});

describe('asCount', () => {
    it('returns non-negative finite numbers', () => {
        expect(asCount(0)).toBe(0);
        expect(asCount(1)).toBe(1);
        expect(asCount(250)).toBe(250);
    });

    it.each([
        -1,
        -0.01,
        Number.NaN,
        Number.POSITIVE_INFINITY,
        Number.NEGATIVE_INFINITY,
        '5',
        null,
        undefined,
        {},
        [],
    ])('returns 0 for negative, non-finite, or non-number input (%s)', (input) => {
        expect(asCount(input)).toBe(0);
    });
});

describe('asStringArray', () => {
    it('keeps string elements including empty strings and drops non-strings', () => {
        expect(asStringArray(['a', '', 1, null, undefined, true, {}, 'b'])).toEqual(['a', '', 'b']);
    });

    it.each([null, undefined, 'abc', 123, {}])(
        'returns [] for non-array input (%s)',
        (input) => {
            expect(asStringArray(input)).toEqual([]);
        },
    );
});

describe('asNumberArray', () => {
    it('keeps finite numbers and drops non-finite or non-number elements', () => {
        expect(
            asNumberArray([0, 1, -3.5, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY, '2', null, undefined, {}]),
        ).toEqual([0, 1, -3.5]);
    });

    it.each([null, undefined, 42, '123', {}])(
        'returns [] for non-array input (%s)',
        (input) => {
            expect(asNumberArray(input)).toEqual([]);
        },
    );
});

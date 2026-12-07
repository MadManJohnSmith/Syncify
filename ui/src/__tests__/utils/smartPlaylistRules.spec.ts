/**
 * #430 — contrato de edición de smart playlists v2.
 * v1 se abre como AND plano; el guardado es siempre v2 y sin migración.
 */
import { describe, expect, it } from 'vitest'
import {
    parseSmartPlaylistRules,
    serializeSmartPlaylistRules,
} from '@/utils/smartPlaylistRules'

describe('smartPlaylistRules', () => {
    it('abre el payload v1 con rules y el objeto v2 con grupos anidados', () => {
        const payload = parseSmartPlaylistRules(
            JSON.stringify({ rules: [{ field: 'album', operator: 'is', value: 'Discovery' }] }),
        )
        expect(payload.match).toBe('all')
        expect(payload.rules).toHaveLength(1)

        const v2 = parseSmartPlaylistRules(
            JSON.stringify({
                version: 2,
                match: 'any',
                rules: [
                    { field: 'favorite', operator: 'is', value: true },
                    {
                        match: 'all',
                        rules: [
                            { field: 'playCount', operator: 'greaterThan', value: 10 },
                            { field: 'duration', operator: 'lessThan', value: 300 },
                        ],
                    },
                ],
                sort: { field: 'playCount', direction: 'desc' },
                limit: 500,
            }),
        )

        expect(v2.match).toBe('any')
        expect(v2.rules[0]).toEqual({ field: 'favorite', operator: 'is', value: 'true' })
        expect(v2.rules[1]).toEqual({
            match: 'all',
            rules: [
                { field: 'playCount', operator: 'greaterThan', value: '10' },
                { field: 'duration', operator: 'lessThan', value: '300' },
            ],
        })
        expect(v2.sort).toEqual({ field: 'playCount', direction: 'desc' })
        expect(v2.limit).toBe(500)
    })

    it('serializa siempre v2 con el mismo documento que se previsualiza', () => {
        const doc = parseSmartPlaylistRules(
            JSON.stringify([{ field: 'genre', operator: 'is', value: 'Rock' }]),
        )
        doc.match = 'any'
        doc.rules.push({
            match: 'all',
            rules: [{ field: 'downloaded', operator: 'is', value: 'true' }],
        })
        doc.sort = { field: 'title', direction: 'asc' }
        doc.limit = 100

        expect(JSON.parse(serializeSmartPlaylistRules(doc))).toEqual({
            version: 2,
            match: 'any',
            rules: [
                { field: 'genre', operator: 'is', value: 'Rock' },
                { match: 'all', rules: [{ field: 'downloaded', operator: 'is', value: 'true' }] },
            ],
            sort: { field: 'title', direction: 'asc' },
            limit: 100,
        })
    })

    it('degrada JSON inválido o campos desconocidos sin romper el builder', () => {
        expect(parseSmartPlaylistRules('{ no json').rules).toEqual([])
        expect(parseSmartPlaylistRules(null).rules).toEqual([])
        expect(
            parseSmartPlaylistRules(
                JSON.stringify([{ field: 'genre; DROP TABLE tracks', operator: 'is', value: 'x' }]),
            ).rules,
        ).toEqual([])
    })
})

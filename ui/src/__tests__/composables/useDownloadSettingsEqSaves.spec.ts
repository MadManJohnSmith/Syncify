/**
 * Guardados del EQ solapados: van en serie y la respuesta de uno anterior no
 * borra lo que se editó después.
 */
import { describe, it, expect, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import type { PlayerEqBand } from '@/api/types'

const writes: Array<{ bands: PlayerEqBand[]; resolve: () => void; reject: () => void }> = []

vi.mock('@/api/settings', () => ({
    settingsApi: {
        setPlayerEqSettings: vi.fn((settings: { bands: PlayerEqBand[] }) =>
            new Promise((resolve, reject) => {
                writes.push({
                    bands: settings.bands,
                    resolve: () => resolve(settings),
                    reject: () => reject(new Error('disk full')),
                })
            })),
    },
    deriveStagingRoot: (p: string) => `${p}/.staging`,
}))

vi.mock('@/composables/useEventBus', () => ({
    useEventBus: () => ({ on: vi.fn() }),
}))

import { useDownloadSettings } from '@/composables/useDownloadSettings'

const band = (gain_db: number): PlayerEqBand[] => [{ kind: 'peak', frequency_hz: 1000, q: 1, gain_db }]

describe('useDownloadSettings: guardados del EQ solapados', () => {
    it('escribe en serie y conserva la última edición', async () => {
        const settings = useDownloadSettings()
        const gain = () => settings.playerEqSettings.bands[0]?.gain_db

        const first = settings.setPlayerEqSettings(band(1))
        const second = settings.setPlayerEqSettings(band(2))
        await flushPromises()
        expect(writes).toHaveLength(1)

        writes[0].resolve()
        await first
        expect(gain()).toBe(2)

        await flushPromises()
        writes[1].resolve()
        await second
        expect(gain()).toBe(2)
    })

    it('si falla el último, vuelve a lo último que sí se guardó', async () => {
        writes.length = 0
        const settings = useDownloadSettings()

        const saved = settings.setPlayerEqSettings(band(3))
        const failed = settings.setPlayerEqSettings(band(4)).catch(() => 'failed')
        await flushPromises()
        writes[0].resolve()
        await saved
        await flushPromises()
        writes[1].reject()

        expect(await failed).toBe('failed')
        expect(settings.playerEqSettings.bands[0]?.gain_db).toBe(3)
    })
})

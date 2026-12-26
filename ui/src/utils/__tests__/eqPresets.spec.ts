import { describe, it, expect } from 'vitest'
import { EQ_PRESETS, graphicBands, graphicGains, matchingPreset } from '../eqPresets'
import { createDefaultEqBand } from '@/api/settings'

describe('eqPresets', () => {
    it('cada ajuste se guarda como 10 bandas y se reconoce al releerlo', () => {
        for (const preset of EQ_PRESETS) {
            const bands = graphicBands(preset.gains)
            expect(bands).toHaveLength(10)
            expect(matchingPreset(graphicGains(bands))).toBe(preset.id)
        }
    })

    it('una curva vacía es plana y una paramétrica propia no se toca', () => {
        expect(matchingPreset(graphicGains([]))).toBe('flat')
        expect(graphicGains([createDefaultEqBand(700)])).toBeNull()
        expect(matchingPreset(null)).toBe('custom')
        expect(graphicGains(graphicBands([18, 0, 0, 0, 0, 0, 0, 0, 0, 0]))).toBeNull()
    })
})

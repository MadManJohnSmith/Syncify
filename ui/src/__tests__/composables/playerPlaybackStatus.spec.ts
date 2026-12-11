import { describe, it, expect } from 'vitest'
import {
    classifyPlaybackError,
    derivePlaybackStatus,
    describePlaybackStatus,
    type PlaybackStatusInput,
} from '../../composables/playerPlaybackStatus'

const base: PlaybackStatusInput = {
    hasTrack: true,
    isLoadingSource: false,
    awaitingNext: false,
    isBuffering: false,
    isPlaying: false,
    ended: false,
    error: null,
    streamError: null,
}

describe('derivePlaybackStatus (#799)', () => {
    it.each([
        ['idle', { hasTrack: false }],
        ['loading', { isLoadingSource: true }],
        ['loading', { awaitingNext: true, ended: true }],
        ['buffering', { isBuffering: true, isPlaying: true }],
        ['playing', { isPlaying: true }],
        ['paused', { isBuffering: true, isPlaying: false }],
        ['paused', {}],
        ['ended', { ended: true }],
        ['error', { error: 'audio output unavailable: device busy' }],
        ['unavailable', { error: 'No se pudo resolver ninguna fuente reproducible' }],
        ['error', { streamError: 'HTTP 500' }],
    ] as const)('%s', (expected, patch) => {
        expect(derivePlaybackStatus({ ...base, ...patch })).toBe(expected)
    })

    it('el final de pista gana al buffering rezagado', () => {
        // `isBuffering` ya se limpia en el evento, pero el estado no depende solo de él.
        expect(derivePlaybackStatus({ ...base, ended: true, isBuffering: false })).toBe('ended')
    })

    it('un error gana a cualquier otro estado', () => {
        expect(derivePlaybackStatus({ ...base, isPlaying: true, isBuffering: true, error: 'boom' })).toBe('error')
    })
})

describe('classifyPlaybackError', () => {
    it.each([
        ['No se pudo resolver ninguna fuente reproducible: tidal', 'unavailable'],
        ['sin fuente: la resolución falló', 'unavailable'],
        ['network is unreachable', 'unavailable'],
        ['Sin conexión', 'unavailable'],
        ['audio output unavailable: device busy', 'error'],
        ['decoder failed', 'error'],
    ] as const)('%s → %s', (message, expected) => {
        expect(classifyPlaybackError(message)).toBe(expected)
    })
})

describe('describePlaybackStatus', () => {
    it('el estado terminado ofrece el icono de play para reiniciar', () => {
        expect(describePlaybackStatus('ended').icon).toBe('play_arrow')
    })

    it('loading y buffering se pintan con spinner; el resto con icono', () => {
        expect(describePlaybackStatus('loading').spinner).toBe(true)
        expect(describePlaybackStatus('buffering').spinner).toBe(true)
        expect(describePlaybackStatus('playing')).toMatchObject({ spinner: false, icon: 'pause' })
        expect(describePlaybackStatus('paused')).toMatchObject({ spinner: false, icon: 'play_arrow' })
    })

    it('el error lleva el motivo en el tooltip', () => {
        expect(describePlaybackStatus('error', 'device busy').label).toContain('device busy')
        expect(describePlaybackStatus('unavailable', 'sin cuenta').label).toContain('sin cuenta')
    })
})

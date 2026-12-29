/**
 * Estado visible del reproductor (#799): una única función pura traduce lo que
 * sabe `usePlayer` (carga, buffer, fin de pista, errores) al estado que pintan
 * el mini reproductor y la barra lateral. Sin esta capa, «Buffering…» quedaba
 * colgado cuando terminaba la pista porque el spinner dependía solo de
 * `isBuffering`.
 */

import type { IconName } from '@/design/icons'

export type PlaybackStatus =
    | 'idle'
    | 'loading'
    | 'buffering'
    | 'playing'
    | 'paused'
    | 'ended'
    | 'error'
    | 'unavailable'

export interface PlaybackStatusInput {
    /** Hay una pista actual en el reproductor. */
    hasTrack: boolean;
    /** El motor está abriendo una fuente (carga iniciada por la UI). */
    isLoadingSource: boolean;
    /** La pista terminó y el backend decide/abre la siguiente. */
    awaitingNext: boolean;
    /** Pausa por buffer de un stream. */
    isBuffering: boolean;
    isPlaying: boolean;
    /** La pista actual llegó a su final natural. */
    ended: boolean;
    error: string | null;
    streamError: string | null;
}

/**
 * Un fallo de «no hay fuente» o de red no es un fallo del motor: el usuario
 * no puede hacer nada con la pista hasta recuperar la conexión o la cuenta.
 */
const UNAVAILABLE_PATTERN =
    /NoPlayableSource|fuente reproducible|sin fuente|no (playable )?source|offline|sin conexi[oó]n|sin red|no network|network is unreachable|connection (refused|reset|timed out)|desconectad|disconnected/i

/** `unavailable` (sin fuente o sin conexión) frente a `error` (el resto). */
export function classifyPlaybackError(message: string): 'error' | 'unavailable' {
    return UNAVAILABLE_PATTERN.test(message) ? 'unavailable' : 'error'
}

export function derivePlaybackStatus(input: PlaybackStatusInput): PlaybackStatus {
    const message = input.error || input.streamError
    if (message) return classifyPlaybackError(message)
    if (input.isLoadingSource || input.awaitingNext) return 'loading'
    if (!input.hasTrack) return 'idle'
    // El buffer solo cuenta mientras el usuario quiere reproducir: una pausa suya manda.
    if (input.isBuffering && input.isPlaying) return 'buffering'
    if (input.ended) return 'ended'
    return input.isPlaying ? 'playing' : 'paused'
}

export interface PlaybackStatusView {
    label: string;
    /** Material Symbols icon; `null` cuando el estado se pinta con spinner. */
    icon: IconName | null;
    spinner: boolean;
}

const VIEWS: Record<PlaybackStatus, PlaybackStatusView> = {
    idle: { label: 'Nothing playing', icon: 'play_arrow', spinner: false },
    loading: { label: 'Loading…', icon: null, spinner: true },
    buffering: { label: 'Buffering…', icon: null, spinner: true },
    playing: { label: 'Pause', icon: 'pause', spinner: false },
    paused: { label: 'Play', icon: 'play_arrow', spinner: false },
    ended: { label: 'Finished: play again', icon: 'play_arrow', spinner: false },
    error: { label: 'Playback error', icon: 'error', spinner: false },
    unavailable: { label: 'Source unavailable', icon: 'cloud_off', spinner: false },
}

/** Etiqueta (tooltip) e icono del botón principal para cada estado. */
export function describePlaybackStatus(status: PlaybackStatus, detail?: string | null): PlaybackStatusView {
    const view = VIEWS[status]
    if ((status === 'error' || status === 'unavailable') && detail) {
        return { ...view, label: `${view.label}: ${detail}` }
    }
    return view
}

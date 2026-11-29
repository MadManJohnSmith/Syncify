/**
 * Estado vivo del crossfade del motor (#137), compartido entre el reproductor
 * (que lo recibe en cada `player:tick`) y Ajustes (que lo muestra junto al
 * ajuste). `null` mientras no haya llegado ningún tick de una pista cargada.
 */
import { readonly, ref } from 'vue'
import type { PlayerCrossfadeState } from '@/api/player'

const state = ref<PlayerCrossfadeState | null>(null)

export function setPlayerCrossfadeState(next: PlayerCrossfadeState | null): void {
    state.value = next
}

export function usePlayerCrossfadeState() {
    return readonly(state)
}

/** Texto honesto para la UI; `null` cuando no hay nada que contar. */
export function crossfadeEngineLabel(value: PlayerCrossfadeState | null): string | null {
    switch (value) {
        case 'waiting':
            return 'Waiting for the next track'
        case 'armed':
            return 'Blend ready for the next track'
        case 'mixing':
            return 'Blending now'
        case 'gapless':
            return 'Next transition stays gapless'
        default:
            return null
    }
}

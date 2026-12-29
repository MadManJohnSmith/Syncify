import { computed, watch, type Ref } from 'vue';
import { buildLyricsDocument } from '../utils/lyricsPresentation';
import { ensureLyrics, useTrackLyricsLookup } from './useNowPlayingExtras';
import type { PlayerTrack } from './usePlayer';

/**
 * Letra de una pista, pedida solo mientras `active` sea verdadero (por
 * ejemplo, mientras el cursor está sobre el reproductor de la barra lateral).
 * Cada activación la vuelve a leer: es una lectura local barata y así recoge
 * una versión que el usuario acabe de fijar. Mientras llega la respuesta se
 * conserva la anterior de la misma pista, sin parpadeo.
 */
export function useTrackLyrics(track: Ref<PlayerTrack | null | undefined>, active: Ref<boolean>) {
    const { lyrics, searching, error } = useTrackLyricsLookup(track);

    watch(
        [track, active],
        ([current, on]) => {
            if (current && on) void ensureLyrics(current);
        },
        { immediate: true },
    );

    const lyricsDocument = computed(() => buildLyricsDocument(lyrics.value));

    return { lyricsDocument, searching, error };
}

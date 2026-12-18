import { computed, ref, shallowRef, watch, type Ref } from 'vue';
import { getLyrics } from '../api/lyrics';
import type { Lyrics } from '../api/types';
import { buildLyricsDocument } from '../utils/lyricsPresentation';

/**
 * Letra de una pista, pedida solo mientras `active` sea verdadero (por
 * ejemplo, mientras el cursor está sobre el reproductor de la barra lateral).
 * Cada activación vuelve a pedirla: es una lectura local barata y así recoge
 * una letra que el reproductor completo acabe de buscar. Mientras llega la
 * nueva respuesta se conserva la anterior de la misma pista, sin parpadeo.
 */
export function useTrackLyrics(trackId: Ref<number | null | undefined>, active: Ref<boolean>) {
    const lyrics = shallowRef<Lyrics | null>(null);
    const loadedFor = ref<number | null>(null);
    const loading = ref(false);
    let request = 0;

    async function load(id: number) {
        const seq = ++request;
        loading.value = true;
        const result = await getLyrics(id).catch(() => null);
        if (seq !== request) return;
        lyrics.value = result;
        loadedFor.value = id;
        loading.value = false;
    }

    watch(
        [() => trackId.value ?? null, active],
        ([id, on]) => {
            if (id === null || id <= 0) {
                request++;
                lyrics.value = null;
                loadedFor.value = null;
                loading.value = false;
                return;
            }
            if (on) void load(id);
        },
        { immediate: true },
    );

    const loaded = computed(() => loadedFor.value !== null && loadedFor.value === (trackId.value ?? null));
    const lyricsDocument = computed(() => buildLyricsDocument(loaded.value ? lyrics.value : null));

    return { lyricsDocument, loaded, loading };
}

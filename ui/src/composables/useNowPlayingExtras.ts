/**
 * Letra y portada animada de la pista que suena, esté o no descargada, y las
 * de la siguiente por adelantado: al pasar de pista ya están listas.
 *
 * La letra vive aquí, por pista, y la leen el reproductor completo y el
 * vistazo de la barra lateral: una búsqueda sirve a los dos y una respuesta
 * tardía nunca pinta la letra de otra pista.
 */
import { computed, onScopeDispose, shallowReactive, watch, type Ref } from 'vue';
import { getPlaybackAnimatedCover, getTrackMetadata } from '../api/library';
import { getLyrics, resolveTrackLyrics, type LyricsResolutionPayload } from '../api/lyrics';
import type { Lyrics } from '../api/types';
import { formatActionError } from './useActionError';
import { projectMetadata, usePlayer, type PlaybackQueueEntry, type PlayerTrack } from './usePlayer';

interface LyricsLookup {
    searching: boolean;
    lyrics: Lyrics | null;
    error: string | null;
}

const MAX_LOOKUPS = 200;
/** Pasar deprisa por varias pistas no lanza una búsqueda por cada una. */
const SETTLE_MS = 250;

const lookups = shallowReactive(new Map<string, LyricsLookup>());
const lyricsInFlight = new Map<string, Promise<Lyrics | null>>();
const coversInFlight = new Map<string, Promise<string | null>>();

/** Una entrada de proveedor (`id` 0) no tiene identidad propia: valen sus nombres. */
function trackKey(track: PlayerTrack): string {
    return track.id > 0 ? `track:${track.id}` : `provider:${track.artist}|${track.title}`;
}

function asLyrics(value: unknown): Lyrics | null {
    const candidate = value as Partial<Lyrics> | null;
    return typeof candidate?.content === 'string' ? (candidate as Lyrics) : null;
}

/** PL-42: la misma letra releída no es una letra nueva. */
function sameLyrics(a: Lyrics, b: Lyrics): boolean {
    return a.id === b.id
        && a.content === b.content
        && a.format === b.format
        && a.sync_level === b.sync_level
        && a.source === b.source
        && a.language === b.language
        && (a.vocal_ttml ?? null) === (b.vocal_ttml ?? null)
        && a.embedded_in_file === b.embedded_in_file;
}

function storeLookup(key: string, lookup: LyricsLookup): void {
    // Conservar el objeto ya pintado evita que los paneles vuelvan arriba.
    const known = lookups.get(key)?.lyrics;
    if (known && lookup.lyrics && sameLyrics(known, lookup.lyrics)) lookup = { ...lookup, lyrics: known };
    lookups.delete(key);
    lookups.set(key, lookup);
    for (const oldest of lookups.keys()) {
        if (lookups.size <= MAX_LOOKUPS) break;
        lookups.delete(oldest);
    }
}

/** Una pista de proveedor no tiene fila que releer: su letra sale de la respuesta. */
function lyricsFromPayload(payload: LyricsResolutionPayload): Lyrics | null {
    const synced = typeof payload.synced_content === 'string' ? payload.synced_content : '';
    const plain = typeof payload.plain_text === 'string' ? payload.plain_text : '';
    const instrumental = payload.is_instrumental === true;
    if (!synced && !plain && !instrumental) return null;
    return {
        id: 0,
        track_id: 0,
        format: instrumental && !synced && !plain ? 'instrumental' : synced ? 'lrc' : 'plain',
        sync_level: synced ? (/<\d{1,3}:\d{2}/.test(synced) ? 'word' : 'line') : 'none',
        source: payload.provider || null,
        content: synced || plain,
        language: null,
        embedded_in_file: false,
        created_at: '',
        vocal_ttml: typeof payload.vocal_ttml === 'string' ? payload.vocal_ttml : null,
    };
}

async function lookUpLyrics(track: PlayerTrack, force = false): Promise<Lyrics | null> {
    if (track.id <= 0) {
        if (!track.artist || !track.title) return null;
        const { artist, title, album } = track;
        return lyricsFromPayload(await resolveTrackLyrics({ artist, title, album, force }));
    }
    if (!force) {
        const stored = asLyrics(await getLyrics(track.id));
        if (stored) return stored;
    }
    // La duración sale de la ficha: la del motor aún puede ser de la anterior.
    // Sin `filePath`: escuchar una pista no reescribe su archivo.
    const meta = await getTrackMetadata(track.id);
    await resolveTrackLyrics({
        artist: meta.artist_name ?? track.artist,
        title: meta.title || track.title,
        album: meta.album_name ?? track.album,
        durationSec: meta.duration_ms ? meta.duration_ms / 1000 : null,
        trackId: track.id,
        force,
    });
    return asLyrics(await getLyrics(track.id));
}

/**
 * Lee la letra guardada y, si no hay, la busca en las fuentes activas.
 * PL-43: con `force` («Refresh lyrics», «Search for lyrics now») busca de
 * verdad aunque haya una guardada o una búsqueda fallida reciente.
 */
export function ensureLyrics(track: PlayerTrack, force = false): Promise<Lyrics | null> {
    const key = trackKey(track);
    const pending = lyricsInFlight.get(key);
    if (pending) return pending;

    const known = lookups.get(key)?.lyrics ?? null;
    if (!force && known && track.id <= 0) return Promise.resolve(known);

    storeLookup(key, { searching: true, lyrics: known, error: null });
    const search = lookUpLyrics(track, force)
        .then((lyrics) => {
            storeLookup(key, { searching: false, lyrics, error: null });
            return lyrics;
        })
        .catch((err: unknown) => {
            console.warn('[player] lyrics lookup failed:', err);
            storeLookup(key, {
                searching: false,
                lyrics: known,
                error: formatActionError(err, 'Lyrics lookup failed'),
            });
            return known;
        })
        .finally(() => lyricsInFlight.delete(key));
    lyricsInFlight.set(key, search);
    return search;
}

/** Letra de `track` tal y como está ahora; se actualiza sola al llegar. */
export function useTrackLyricsLookup(track: Ref<PlayerTrack | null | undefined>) {
    const lookup = computed(() => (track.value ? lookups.get(trackKey(track.value)) : undefined));
    return {
        lyrics: computed(() => lookup.value?.lyrics ?? null),
        searching: computed(() => lookup.value?.searching ?? false),
        error: computed(() => lookup.value?.error ?? null),
    };
}

/** Ruta local de la portada animada del álbum, o `null` si no tiene. */
export function ensureAnimatedCover(track: PlayerTrack): Promise<string | null> {
    if (track.id <= 0 && (!track.artist || !track.album)) return Promise.resolve(null);
    const key = track.album ? `${track.artist}|${track.album}` : trackKey(track);
    const pending = coversInFlight.get(key);
    if (pending) return pending;
    const search = getPlaybackAnimatedCover(track)
        .catch((error: unknown) => {
            console.warn('[player] animated cover lookup failed:', error);
            return null;
        })
        .finally(() => coversInFlight.delete(key));
    coversInFlight.set(key, search);
    return search;
}

async function entryTrack(entry: PlaybackQueueEntry): Promise<PlayerTrack | null> {
    if (entry.track) return entry.track;
    if (entry.trackId <= 0) return null;
    return projectMetadata(await getTrackMetadata(entry.trackId));
}

/** Prepara lo que suena y, cuando está, lo siguiente de la cola. */
export function useNowPlayingPreload(): void {
    const player = usePlayer();
    let timer: ReturnType<typeof setTimeout> | null = null;
    let run = 0;

    async function preload(track: PlayerTrack): Promise<void> {
        const mine = ++run;
        await Promise.all([ensureLyrics(track), ensureAnimatedCover(track)]);
        const upcoming = player.queue?.value?.[0];
        if (mine !== run || !upcoming) return;
        const following = await entryTrack(upcoming).catch(() => null);
        if (mine !== run || !following) return;
        await Promise.all([ensureLyrics(following), ensureAnimatedCover(following)]);
    }

    function cancel() {
        if (timer !== null) clearTimeout(timer);
        timer = null;
        run++;
    }

    watch(
        () => [
            player.isPlaying?.value ? player.current?.value : null,
            player.queue?.value?.[0]?.entryId,
        ] as const,
        ([track]) => {
            cancel();
            if (!track) return;
            timer = setTimeout(() => void preload(track), SETTLE_MS);
        },
        { immediate: true },
    );
    onScopeDispose(cancel);
}

/**
 * Local player — Phase 1 (queue with identity, persistent modes, listen
 * crediting, restore after restart, MediaSession).
 *
 * Singleton driven by the native engine (`syncify-player` in Rust,
 * rodio + symphonia) through the typed transport in `api/player.ts`: the
 * backend command `player_load_track` picks the downloaded file when it
 * exists and otherwise resolves a progressive Qobuz/Tidal stream (Fase 2;
 * the URL never leaves the backend). The legacy HTML5 Audio +
 * `syncify-media://` path was removed after Fase 0 proved the WebKitGTK
 * media engine cannot consume custom-scheme audio (see
 * `docs/auditoria/playback-fase0-evidencia-2026-10-17.md`).
 *
 * Since #131 (P00) the queue, history, current track, position, modes and
 * volume live in SQLite on the backend (`api/playbackQueue.ts`); this
 * composable is a view over those commands. The old localStorage key
 * `syncify.playerState.v1` is discarded without migration.
 *
 * Since #132 (P01) the backend also decides the next track and credits the
 * listen: on the natural end of a track it advances the queue itself
 * (`repeat one/all` and the shuffle order are resolved in Rust, over the
 * persisted aggregate) and notifies through `player:advanced`; it accumulates
 * the 30 real seconds and calls its own crediting once per session. This
 * composable no longer times playback and no longer advances on `ended` —
 * it syncs its projection from the backend event.
 *
 * Phase rules:
 * - Restoring after a restart ALWAYS resolves again: library entries use
 *   `playerLoadTrack` and provider entries use `playerLoadQueueEntry`. The
 *   persisted state never stores `file_path`, the full track DTO, or engine
 *   state. The engine loads paused at the saved position.
 * - Importing this module fires no playback: restoration
 *   is lazy (`restoreFromPersistence`) and the status bar player invokes it on mount.
 * - Engine events carry the load `seq`: everything from an already replaced
 *   track is discarded.
 */
import { formatActionError } from './useActionError'
import { computed, ref, watch } from 'vue'
import { getTrackMetadata, type TrackMetadataWithSources } from '../api/library'
import {
    onPlayerAdvanceFailed,
    onPlayerAdvanced,
    onPlayerEnded,
    onPlayerModesChanged,
    onPlayerPrefetchState,
    onPlayerQueueEnded,
    onPlayerQueueEntryChanged,
    onPlayerStreamState,
    onPlayerTick,
    playerLoadQueueEntry,
    playerLoadTrack,
    playerPause,
    playerResume,
    playerSeek,
    playerSetRate,
    playerSetVolume,
    playerStop,
    type PlayerAdvanced,
    type PlayerEngineState,
    type PlayerStreamQuality,
} from '../api/player'
import {
    getPlaybackQueueSnapshot,
    playbackHistoryClear,
    playbackQueueClear,
    playbackQueueEnqueue,
    playbackQueueEnqueueProviderItem,
    playbackQueueRemove,
    playbackQueueReorder,
    playbackQueueReturnToPendingAndSetCurrentEntry,
    playbackQueueSetCurrent,
    playbackQueueSetCurrentEntry,
    playbackStateReset,
    playbackStateSetModes,
    playbackStateSetPosition,
    playbackStateSetVolume,
    type PlaybackQueueEntryDto,
} from '../api/playbackQueue'
import { setPlayerCrossfadeState } from './playerCrossfadeState'
import { derivePlaybackStatus } from './playerPlaybackStatus'
import { useToast } from './useToast'
import { getSimilarTracks } from '../api/dashboard'
import { resolveMetadataQuality } from '../utils/playerTrack'

/**
 * Outcome of queueing a track: 'started' means playback began right away
 * (nothing was loaded), 'queued' means it waits in the up-next queue.
 */
export type QueueOutcome = 'queued' | 'started'

export interface PlayerTrack {
    id: number;
    title: string;
    artist: string;
    album?: string | null;
    coverUrl?: string | null;
    /** Corazón al cargar la pista; manda `favoriteState` en cuanto contesta. */
    isFavorite?: boolean;
    durationMs?: number | null;
    quality?: string | null;
    albumId?: number | null;
    artistId?: number | null;
    explicit?: boolean | null;
}

export type RepeatMode = 'off' | 'all' | 'one'

/**
 * Queue entry with its own identity: allows duplicates and stable
 * reordering. `track` is the safe projection (without file_path) when known;
 * restored entries get it just before playing.
 */
export interface PlaybackQueueEntry {
    entryId: string;
    /** `0` mientras la entrada sigue siendo un ítem de proveedor. */
    trackId: number;
    serviceId?: number | null;
    serviceTrackId?: string | null;
    promotionError?: string | null;
    track?: PlayerTrack;
}

// ---------------------------------------------------------------------------
// Constants and utilities
// ---------------------------------------------------------------------------

const HISTORY_LIMIT = 100;
/**
 * Esquema antiguo de localStorage de reproducción (#131): se descarta sin
 * migración en cada restauración; la UI ya no escribe nunca esta clave.
 */
const LEGACY_STORAGE_KEY = 'syncify.playerState.v1';

function clampVolume(v: number): number {
    if (!Number.isFinite(v)) return 1;
    return Math.min(1, Math.max(0, v));
}

/** Canonical UUID v4 (lowercase with hyphens); manual fallback for environments without randomUUID. */
function uuidV4(): string {
    const c = globalThis.crypto;
    if (c && typeof c.randomUUID === 'function') return c.randomUUID();
    const bytes = new Uint8Array(16);
    if (c && typeof c.getRandomValues === 'function') {
        c.getRandomValues(bytes);
    } else {
        for (let i = 0; i < 16; i++) bytes[i] = Math.floor(Math.random() * 256);
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    const hex = Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');
    return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/**
 * Classifier for definitive library errors (deleted track, invalid UUID,
 * broken FK): they are discarded without retrying. Everything else (busy DB,
 * IPC down) is treated as transient. Messages come from the backend as
 * text; the classifier tolerates wording variations.
 */
export function isDefinitiveLibraryError(message: string): boolean {
    const m = message.toLowerCase();
    return m.includes('no existe')
        || m.includes('inexistente')
        || m.includes('no such')
        || m.includes('not found')
        || m.includes('foreign key')
        || m.includes('inválido')
        || m.includes('invalid');
}

/** Strict projection of the DTO to PlayerTrack: never drags file_path/URLs along. */
export function projectMetadata(meta: TrackMetadataWithSources): PlayerTrack {
    const out: PlayerTrack = {
        id: meta.track_id,
        title: meta.title,
        artist: meta.artist_name ?? 'Unknown Artist',
        album: meta.album_name ?? null,
        coverUrl: meta.cover_art_url ?? null,
        isFavorite: meta.is_favorite,
    };
    if (meta.duration_ms != null && Number.isFinite(meta.duration_ms) && meta.duration_ms > 0) {
        out.durationMs = meta.duration_ms;
    }
    const quality = resolveMetadataQuality(meta);
    if (quality) out.quality = quality;
    if (meta.album_id != null) out.albumId = meta.album_id;
    if (meta.artist_id != null) out.artistId = meta.artist_id;
    if (typeof meta.explicit === 'boolean') out.explicit = meta.explicit;
    return out;
}

/** Rechazo del backend a una carga que otra más reciente dejó sin efecto. */
function isReplacedLoad(message: string): boolean {
    return message.startsWith('carga reemplazada');
}

function isProviderEntry(entry: PlaybackQueueEntry): boolean {
    return entry.trackId === 0;
}

const PROVIDER_TRACKS_STORAGE_KEY = 'syncify:provider-tracks';
const PROVIDER_TRACKS_LIMIT = 200;

/**
 * PL-22: el backend solo guarda la identidad de una entrada de catálogo; lo
 * que la UI sabía de ella (título, artista, portada) se conserva aquí para el
 * avance automático y el reinicio.
 */
function storedProviderTracks(): Record<string, PlayerTrack> {
    try {
        const stored: unknown = JSON.parse(localStorage.getItem(PROVIDER_TRACKS_STORAGE_KEY) ?? '{}');
        return stored && typeof stored === 'object' ? stored as Record<string, PlayerTrack> : {};
    } catch {
        return {};
    }
}

function rememberProviderTrack(serviceId: number, serviceTrackId: string, track: PlayerTrack): void {
    const key = `${serviceId}:${serviceTrackId}`;
    const stored = storedProviderTracks();
    delete stored[key];
    stored[key] = track;
    const kept = Object.entries(stored).slice(-PROVIDER_TRACKS_LIMIT);
    try {
        localStorage.setItem(PROVIDER_TRACKS_STORAGE_KEY, JSON.stringify(Object.fromEntries(kept)));
    } catch {
        /* sin almacenamiento: dura lo que la sesión */
    }
}

/** Proyección honesta: una efímera no tiene todavía metadatos de biblioteca. */
function providerProjection(entry: PlaybackQueueEntry): PlayerTrack {
    return entry.track
        ?? storedProviderTracks()[`${entry.serviceId}:${entry.serviceTrackId}`]
        ?? { id: 0, title: 'Catalog track', artist: '', album: null, coverUrl: null };
}

function mapQueueEntry(dto: PlaybackQueueEntryDto): PlaybackQueueEntry {
    const entry: PlaybackQueueEntry = {
        entryId: dto.entry_id,
        trackId: dto.track_id,
        serviceId: dto.service_id ?? null,
        serviceTrackId: dto.service_track_id ?? null,
        promotionError: dto.promotion_error ?? null,
    };
    return isProviderEntry(entry) ? { ...entry, track: providerProjection(entry) } : entry;
}

function shuffled<T>(arr: T[]): T[] {
    const a = [...arr];
    for (let i = a.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1));
        [a[i], a[j]] = [a[j], a[i]];
    }
    return a;
}

// ---------------------------------------------------------------------------
// Singleton state
// ---------------------------------------------------------------------------

/**
 * Generation of the engine load owned by this composable (0 = none). Engine
 * events carry it; anything else belongs to a replaced track and is ignored.
 */
let engineSeq = 0;
/** Path loaded in the engine; `null` plays the role `audio.src` had (nothing loaded). */
let loadedPath: string | null = null;
/** Last engine state (tick-confirmed or optimistic); mirrors `audio.paused`. */
let engineState: PlayerEngineState = 'stopped';

const currentEntry = ref<PlaybackQueueEntry | null>(null);
const current = computed<PlayerTrack | null>({
    get: () => currentEntry.value?.track ?? null,
    // Direct write supported (state injection; layout specs use it
    // to simulate "playing"): wraps the track in an entry with its own
    // identity without touching queue or history.
    set: (track) => {
        currentEntry.value = track ? { entryId: uuidV4(), trackId: track.id, track } : null;
    },
});
const isPlaying = ref(false);
const positionSec = ref(0);
const durationSec = ref(0);
const playbackRate = ref(1);
const error = ref<string | null>(null);
const isLoadingSource = ref(false);
/** Streaming: pausa por buffer (el motor espera a que la descarga avance). */
const isBuffering = ref(false);
/** Calidad realmente en reproducción (etiqueta honesta), si es streaming. */
const streamQuality = ref<PlayerStreamQuality | null>(null);
/** Error de descarga del stream (se limpia en la siguiente carga). */
const streamError = ref<string | null>(null);
/** La pista actual llegó a su final natural (`player:ended`); se limpia en la siguiente carga. */
const trackEnded = ref(false);
/** Tras `player:ended` el backend decide/abre la siguiente; hasta `advanced`, `advance-failed` o `queue-ended`. */
const awaitingNext = ref(false);

/**
 * Estado visible del reproductor (#799): inactivo, cargando, buffering,
 * reproduciendo, en pausa, terminado, error o fuente no disponible. Una sola
 * función pura (`derivePlaybackStatus`) lo calcula para que el mini
 * reproductor no dependa de un flag suelto.
 */
const playbackStatus = computed(() => derivePlaybackStatus({
    hasTrack: currentEntry.value !== null,
    isLoadingSource: isLoadingSource.value,
    awaitingNext: awaitingNext.value,
    isBuffering: isBuffering.value,
    isPlaying: isPlaying.value,
    ended: trackEnded.value,
    error: error.value,
    streamError: streamError.value,
}));
/** Motivo del error visible (tooltip), si lo hay. */
const playbackStatusDetail = computed(() => error.value || streamError.value || null);

// PL-09 / PL-10: Fullscreen / expanded player state and actions
const isFullscreenOpen = ref(false);

function openFullscreen(): void {
    isFullscreenOpen.value = true;
}

function closeFullscreen(): void {
    isFullscreenOpen.value = false;
}

function toggleFullscreen(): void {
    isFullscreenOpen.value = !isFullscreenOpen.value;
}

// PL-10: Listen for the event fired from the sidebar menu (App.vue:483)
if (typeof window !== 'undefined') {
    window.addEventListener('syncify:open-fullscreen-player', () => {
        openFullscreen();
    });
}

// Queue (extended FE-9): pending entries with their own identity; `upNext` is kept
// as a compatible projection for previous consumers.
const queue = ref<PlaybackQueueEntry[]>([]);
const history = ref<PlaybackQueueEntry[]>([]);
const shuffle = ref(false);
const repeat = ref<RepeatMode>('off');
const volume = ref(1);
const muted = ref(false);

/** Pre-shuffle base order of the pending entries (entryIds). Not reactive: the mutations keep it in sync. */
let baseOrder: string[] = [];

/**
 * Transición de reproducción en curso: cada acción que cambia de pista la
 * invalida (y `stop` aborta la activa). NO es una generación: la generación es
 * la `seq` que publica el backend — viaja en el resultado de la carga
 * (`engineSeq`) y en los eventos, que se descartan por ella; este token sólo
 * cancela trabajo asíncrono cuya respuesta ya no interesa.
 */
interface Transition {
    aborted: boolean;
}

let activeTransition: Transition | null = null;

/** PL-24: saltos del avance manual que está cargando; `null` si no hay ninguno. */
let advancingSkips: number | null = null;
/**
 * PL-23: pistas que «previous» devolvió a pendientes antes de que la carga
 * confirmara, de la más antigua a la más reciente.
 */
let unconfirmedBacks: PlaybackQueueEntry[] = [];
/**
 * PL-29: una carga fallida deja sonando la pista anterior; si el backend ya
 * publicó otra generación, sus ticks llegan con ella. Se reconoce por duración
 * y posición.
 */
let survivingLoad: { positionSec: number; durationSec: number } | null = null;

/** Abre una transición y deja sin efecto la anterior (si la hay). */
function beginTransition(): Transition {
    playbackRequestSeq += 1;
    advancingSkips = null;
    const transition: Transition = { aborted: false };
    if (activeTransition) activeTransition.aborted = true;
    activeTransition = transition;
    return transition;
}

/** Effective engine volume: mute is sent as 0, like `audio.muted` did. */
function effectiveEngineVolume(): number {
    return muted.value ? 0 : clampVolume(volume.value);
}

/**
 * Engine failures are shown with the backend's sanitized message (the engine
 * never puts paths in its error text).
 */
function reportEngineFailure(err: unknown): void {
    error.value = formatActionError(err);
    isPlaying.value = false;
    setMediaSessionPlaybackState('paused');
}

// ---------------------------------------------------------------------------
// «Reproducir desde aquí» (#798): saltar pistas que fallan y rellenar la cola
// por ventanas
// ---------------------------------------------------------------------------

/** Fallos seguidos tras los que la reproducción se detiene en vez de seguir saltando. */
export const MAX_CONSECUTIVE_PLAY_FAILURES = 10;
/** Con menos pendientes que esto, el alimentador pide la siguiente ventana. */
export const QUEUE_REFILL_THRESHOLD = 25;

/**
 * Pide la siguiente ventana de pistas de la consulta que originó la cola.
 * Devuelve `[]` cuando se acabaron. Con 30k pistas la cola no se carga de una
 * vez: la vista pagina su consulta y el reproductor encola por ventanas.
 */
export type QueueFeeder = () => Promise<PlayerTrack[]>;

export interface PlayFromOptions {
    /** Ventanas siguientes de la misma consulta (filtro y orden de la vista). */
    loadMore?: QueueFeeder;
}

/** La cola actual viene de «Reproducir desde aquí»: una pista que falla se salta. */
let skipFailedTracks = false;
let queueFeeder: QueueFeeder | null = null;
let feederBusy = false;
let consecutiveFailures = 0;
let skippedTitles: string[] = [];

/** Anota una pista saltada; `true` si se alcanzó el tope de fallos seguidos. */
function noteSkippedTrack(title: string): boolean {
    skippedTitles.push(title);
    consecutiveFailures += 1;
    return consecutiveFailures >= MAX_CONSECUTIVE_PLAY_FAILURES;
}

/** Aviso discreto, uno solo por tanda, de las pistas saltadas. */
function flushSkippedNotice(capReached = false): void {
    if (skippedTitles.length === 0) return;
    const titles = skippedTitles;
    skippedTitles = [];
    const toast = useToast();
    if (capReached) {
        toast.warning(
            'Playback stopped',
            `${titles.length} tracks in a row could not be played, so the queue was paused.`,
        );
        return;
    }
    toast.info(
        titles.length === 1 ? `Skipped "${titles[0]}"` : `Skipped ${titles.length} tracks`,
        titles.length === 1
            ? 'It could not be played.'
            : 'They could not be played.',
    );
}

function resetSkipSession(): void {
    skipFailedTracks = false;
    queueFeeder = null;
    consecutiveFailures = 0;
    skippedTitles = [];
}

/**
 * Mantiene la cola con unas decenas de pendientes: cuando baja del umbral
 * pide la siguiente ventana al alimentador y la encola al final.
 */
async function topUpFromFeeder(): Promise<void> {
    const feeder = queueFeeder;
    if (!feeder || feederBusy || queue.value.length >= QUEUE_REFILL_THRESHOLD) return;
    feederBusy = true;
    try {
        const more = await feeder();
        if (feeder !== queueFeeder) return; // la cola se reemplazó mientras tanto
        if (more.length === 0) {
            queueFeeder = null;
            void maybeAutoplay();
            return;
        }
        // PL-21: con shuffle cada ventana entra barajada; el orden base sigue
        // siendo el de la consulta.
        const positions = more.map((_, i) => i);
        const order = shuffle.value ? shuffled(positions) : positions;
        const incoming = order.map(i => more[i]);
        let ids: string[] = [];
        try {
            ids = await enqueueSerializedQueueWrite(() =>
                playbackQueueEnqueue(incoming.map(t => t.id), false),
            );
        } catch (err) {
            console.warn(`[player] queue window not persisted: ${formatActionError(err)}`);
        }
        if (feeder !== queueFeeder) return;
        const entries: PlaybackQueueEntry[] = incoming.map((track, i) => ({
            entryId: ids[i] ? ids[i] : uuidV4(),
            trackId: track.id,
            track,
        }));
        queue.value = [...queue.value, ...entries];
        baseOrder = [...baseOrder, ...positions.map(i => entries[order.indexOf(i)].entryId)];
    } catch (err) {
        console.warn(`[player] could not load the next queue window: ${formatActionError(err)}`);
    } finally {
        feederBusy = false;
    }
}

// ---------------------------------------------------------------------------
// Autoplay y radio de canción: la cola sigue con pistas parecidas
// ---------------------------------------------------------------------------

const AUTOPLAY_STORAGE_KEY = 'syncify:autoplay';
const AUTOPLAY_BATCH = 5;
const RADIO_BATCH = 20;

function storedAutoplay(): boolean {
    try {
        return localStorage.getItem(AUTOPLAY_STORAGE_KEY) === '1';
    } catch {
        return false;
    }
}

const autoplay = ref(storedAutoplay());
const AUTOPLAY_ENTRIES_STORAGE_KEY = 'syncify:autoplay-entry-ids';
/**
 * Entradas que puso el autoplay: ceden el sitio a lo que encole el usuario y,
 * si fallan, se saltan. Las pendientes se guardan para sobrevivir al reinicio.
 */
const autoplayEntryIds = new Set<string>();

function storedAutoplayEntryIds(): string[] {
    try {
        const ids: unknown = JSON.parse(localStorage.getItem(AUTOPLAY_ENTRIES_STORAGE_KEY) ?? '[]');
        return Array.isArray(ids) ? ids.filter((id): id is string => typeof id === 'string') : [];
    } catch {
        return [];
    }
}

function persistAutoplayEntryIds(): void {
    const ids = queue.value.map(e => e.entryId).filter(id => autoplayEntryIds.has(id));
    try {
        localStorage.setItem(AUTOPLAY_ENTRIES_STORAGE_KEY, JSON.stringify(ids));
    } catch {
        /* sin almacenamiento: dura lo que la sesión */
    }
}
let autoplayBusy = false;
/** Generación en la que el backend dio la cola por terminada. */
let queueEndedSeq: number | null = null;
/** Cambia con cada acción de reproducir o parar. */
let playbackRequestSeq = 0;
/** Reemplazos de cola en curso: mientras dure uno, el autoplay no escribe. */
const queueReplacements = ref(0);
/** Pista en la que el usuario vació la cola: ahí no se vuelve a rellenar. */
let autoplayHeldFor: string | null = null;

async function similarTracks(seedId: number, excludeIds: number[], limit: number): Promise<PlayerTrack[]> {
    const found = await getSimilarTracks(seedId, excludeIds, limit);
    return found.map(t => ({
        id: t.track_id,
        title: t.title,
        artist: t.artist_name ?? 'Unknown Artist',
        album: t.album_title,
        coverUrl: t.cover_art_url,
    }));
}

/** El autoplay solo actúa sobre una pista de biblioteca sin nada detrás. */
function autoplaySeed(): PlaybackQueueEntry | null {
    const seed = currentEntry.value;
    // Una pista que acabó sola sigue valiendo de semilla; una pausa o un stop, no.
    if (!autoplay.value || repeat.value !== 'off' || !(isPlaying.value || trackEnded.value)) return null;
    if (queueReplacements.value > 0) return null;
    if (queueFeeder || queue.value.length > 0) return null;
    if (!seed || seed.trackId <= 0 || seed.entryId === autoplayHeldFor) return null;
    return seed;
}

async function maybeAutoplay(): Promise<void> {
    const seed = autoplaySeed();
    if (!seed || autoplayBusy) return;
    autoplayBusy = true;
    let stale = false;
    try {
        const heard = history.value.map(e => e.trackId).filter(id => id > 0);
        let more = await similarTracks(seed.trackId, heard, AUTOPLAY_BATCH);
        // Biblioteca pequeña ya recorrida entera: se permite repetir.
        if (more.length === 0) more = await similarTracks(seed.trackId, [], AUTOPLAY_BATCH);
        stale = autoplaySeed()?.entryId !== seed.entryId;
        if (stale || more.length === 0) return;
        let ids: string[] = [];
        try {
            ids = await enqueueSerializedQueueWrite(() =>
                playbackQueueEnqueue(more.map(t => t.id), false),
            );
        } catch (err) {
            console.warn(`[player] autoplay tracks not persisted: ${formatActionError(err)}`);
        }
        // Mientras se persistía, la cola pudo cambiar: lo escrito se retira.
        stale = autoplaySeed()?.entryId !== seed.entryId;
        if (stale) {
            for (const id of ids) persistQueueWrite('remove', () => playbackQueueRemove(id));
            return;
        }
        const entries: PlaybackQueueEntry[] = more.map((track, i) => ({
            entryId: ids[i] ? ids[i] : uuidV4(),
            trackId: track.id,
            track,
        }));
        for (const entry of entries) autoplayEntryIds.add(entry.entryId);
        queue.value = [...queue.value, ...entries];
        baseOrder = [...baseOrder, ...entries.map(e => e.entryId)];
        // La pista acabó y el backend ya cerró la cola antes de que llegaran:
        // nadie más va a avanzar.
        if (queueEndedSeq === engineSeq) {
            queueEndedSeq = null;
            void advanceTrack();
        }
    } catch (err) {
        console.warn(`[player] autoplay could not pick the next tracks: ${formatActionError(err)}`);
    } finally {
        autoplayBusy = false;
        if (stale) void maybeAutoplay();
    }
}

function dropAutoplayEntries(): void {
    for (const entry of queue.value.filter(e => autoplayEntryIds.has(e.entryId))) {
        removePending(entry.entryId);
        persistQueueWrite('remove', () => playbackQueueRemove(entry.entryId));
    }
    autoplayEntryIds.clear();
}

// Altas, bajas y vaciados pasan todos por reasignar la cola.
watch(queue, persistAutoplayEntryIds);

function setAutoplay(on: boolean): void {
    autoplay.value = on;
    autoplayHeldFor = null;
    // Activarlo sobre una cola ya terminada la rellena, pero no arranca sola.
    queueEndedSeq = null;
    try {
        localStorage.setItem(AUTOPLAY_STORAGE_KEY, on ? '1' : '0');
    } catch {
        /* sin almacenamiento: dura lo que la sesión */
    }
    if (on) void maybeAutoplay();
    else dropAutoplayEntries();
}

/**
 * Radio de canción: suena la semilla y detrás pistas parecidas de la
 * biblioteca, por tandas. Devuelve `false` si no hay ninguna parecida.
 */
async function startRadio(seed: PlayerTrack): Promise<boolean> {
    const request = ++playbackRequestSeq;
    const first = await similarTracks(seed.id, [], RADIO_BATCH);
    // Otra reproducción o un stop llegaron mientras se buscaba: mandan ellos.
    if (request !== playbackRequestSeq) return true;
    if (first.length === 0) return false;
    const seen = [seed.id, ...first.map(t => t.id)];
    await replaceQueueAndPlay([seed, ...first], {
        skipFailures: true,
        loadMore: async () => {
            const more = await similarTracks(seed.id, seen, RADIO_BATCH);
            seen.push(...more.map(t => t.id));
            return more;
        },
    });
    return true;
}

watch(
    () => [currentEntry.value?.entryId, isPlaying.value, queue.value.length === 0, repeat.value,
        queueReplacements.value],
    () => { void maybeAutoplay(); },
);

const upNext = computed<PlayerTrack[]>(() =>
    queue.value.map(entry => isProviderEntry(entry)
        ? providerProjection(entry)
        : entry.track ?? {
            id: entry.trackId,
            title: `Track #${entry.trackId}`,
            artist: '',
            album: null,
            coverUrl: null,
        }),
);

// ---------------------------------------------------------------------------
// Persistence (backend, SQLite — api/playbackQueue.ts; #131)
// ---------------------------------------------------------------------------

function isValidRepeat(v: string): v is RepeatMode {
    return v === 'off' || v === 'all' || v === 'one';
}

/**
 * Cadena FIFO que serializa todas las escrituras de mutación sobre la cola de
 * reproducción en SQLite: evita que un `reorder` alcance al backend antes de un
 * `set-current`/`remove`/`enqueue` previo (causa directa de `QueueReorderMismatch`).
 */
let queueWriteChain: Promise<unknown> = Promise.resolve();
/** Sube al reemplazar la cola: lo pendiente de la anterior ya no sale. */
let queueGeneration = 0;

class SupersededQueueWrite extends Error {
    constructor() {
        super('superseded by a newer queue');
    }
}

/** `keep`: ajustes (volumen, modos) que valen para cualquier cola. */
function enqueueSerializedQueueWrite<T>(op: () => Promise<T>, keep = false): Promise<T> {
    const generation = queueGeneration;
    const next = queueWriteChain.then(() => {
        if (!keep && generation !== queueGeneration) throw new SupersededQueueWrite();
        return Promise.resolve(op());
    });
    queueWriteChain = next.catch(() => {});
    return next;
}

/**
 * Cada mutación del agregado se refleja en el backend con SU comando (la
 * cola, el historial, la pista actual, la posición, los modos y el volumen
 * viven en SQLite desde #131). Un fallo de persistencia jamás corta la
 * reproducción: se registra y el estado en memoria sigue mandando hasta la
 * siguiente mutación que lo reconcilie.
 */
function persistQueueWrite(what: string, op: () => Promise<unknown>): void {
    const keep = what === 'volume' || what === 'modes';
    enqueueSerializedQueueWrite(() => Promise.resolve(op()), keep).catch((err: unknown) => {
        if (err instanceof SupersededQueueWrite) return;
        console.warn(`[player] persisting queue failed (${what}): ${formatActionError(err)}`);
    });
}

// ---------------------------------------------------------------------------
// Listen crediting: owned by the backend since P01 (#132). Rust accumulates
// the 30 real seconds in its ticker and credits once per session; the UI
// never times playback.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// MediaSession (feature detection by symbol, clean degradation)
// ---------------------------------------------------------------------------

function mediaSessionAvailable(): boolean {
    return typeof navigator !== 'undefined' && 'mediaSession' in navigator;
}

function setMediaSessionPlaybackState(state: MediaSessionPlaybackState): void {
    if (!mediaSessionAvailable()) return;
    // `playbackState` is a property of the standard, not a method.
    try {
        navigator.mediaSession.playbackState = state;
    } catch {
        // Clean degradation.
    }
}

function updateMediaSessionMetadata(track: PlayerTrack): void {
    if (!mediaSessionAvailable()) return;
    if (typeof MediaMetadata !== 'function') return;
    try {
        navigator.mediaSession.metadata = new MediaMetadata({
            title: track.title,
            artist: track.artist,
            ...(track.album ? { album: track.album } : {}),
            ...(track.coverUrl ? { artwork: [{ src: track.coverUrl }] } : {}),
        });
    } catch {
        // Clean degradation.
    }
}

/**
 * Publica metadatos y modos en el panel MPRIS del escritorio (Linux). El
 * transporte (estado + posición) lo publica el ticker del backend; aquí va
 * sólo lo que únicamente sabe la UI. En el resto de plataformas es un no-op.
 *
 * La pista llega por parámetro: al empezar a sonar la carga se confirma antes
 * de que `currentEntry` apunte a la pista nueva.
 */
function updateMediaSessionPosition(): void {
    if (!mediaSessionAvailable()) return;
    const ms = navigator.mediaSession;
    if (typeof ms?.setPositionState !== 'function') return;
    const duration = durationSec.value;
    const position = positionSec.value;
    const rate = playbackRate.value;
    if (!Number.isFinite(duration) || duration <= 0) return;
    if (!Number.isFinite(position) || position < 0) return;
    try {
        ms.setPositionState({
            duration,
            position: Math.min(position, duration),
            playbackRate: Number.isFinite(rate) && rate > 0 ? rate : 1,
        });
    } catch {
        // Some backends reject out-of-range combinations.
    }
}

/**
 * True after clearMediaSession: the action handlers were unregistered and
 * the next playback start must re-register them. Without this, stop()
 * killed the media keys/MPRIS until an app restart: bindEngineEvents
 * (which registers the handlers) only runs ONCE per module lifetime.
 */
let mediaSessionHandlersCleared = false;

function clearMediaSession(): void {
    if (!mediaSessionAvailable()) return;
    const ms = navigator.mediaSession;
    try {
        ms.metadata = null;
    } catch {
        // Clean degradation.
    }
    if (typeof ms?.setActionHandler !== 'function') return;
    const unset = (action: MediaSessionAction) => {
        try {
            ms.setActionHandler(action, null);
        } catch {
            // Action not supported by the backend.
        }
    };
    unset('play');
    unset('pause');
    unset('previoustrack');
    unset('nexttrack');
    unset('seekto');
    mediaSessionHandlersCleared = true;
    setMediaSessionPlaybackState('none');
}

function bindMediaSessionHandlers(): void {
    if (!mediaSessionAvailable()) return;
    const ms = navigator.mediaSession;
    if (typeof ms?.setActionHandler !== 'function') return;
    const set = (action: MediaSessionAction, handler: MediaSessionActionHandler) => {
        try {
            ms.setActionHandler(action, handler);
        } catch {
            // Action not supported by the backend.
        }
    };
    // The handlers delegate to the same player actions (same next/previous
    // rules as the UI).
    set('play', () => { void playIdle(); });
    set('pause', () => { pausePlayback(); });
    set('previoustrack', () => { void previous(); });
    set('nexttrack', () => { next(); });
    set('seekto', details => {
        if (details && typeof details.seekTime === 'number' && Number.isFinite(details.seekTime)) {
            seek(details.seekTime);
        }
    });
    mediaSessionHandlersCleared = false;
}

// ---------------------------------------------------------------------------
// Engine events (native player)
// ---------------------------------------------------------------------------

let bound = false;

function bindEngineEvents(): void {
    if (bound) return;
    bound = true;
    void onPlayerTick(tick => {
        // Stale events from an already replaced track are discarded.
        if (tick.seq !== engineSeq) {
            if (!isSurvivingTick(tick.seq, tick.positionSec, tick.durationSec)) return;
            engineSeq = tick.seq;
        }
        // PL-29: la pista anterior sigue sonando; el error de la carga que
        // falló ya se avisó y no describe lo que suena.
        if (survivingLoad && !isLoadingSource.value && tick.state === 'playing') {
            survivingLoad = null;
            error.value = null;
        }
        const wasPlaying = isPlaying.value;
        engineState = tick.state;
        // Pausa por buffer: el motor está pausado pero la intención del usuario
        // sigue siendo reproducir. Un pause manual (isPlaying ya `false`) no se
        // revierte con ticks posteriores.
        isPlaying.value = tick.state === 'playing'
            || (tick.state === 'paused' && isBuffering.value && wasPlaying);
        if (tick.state === 'playing') {
            trackEnded.value = false;
            awaitingNext.value = false;
            // #821: el motor solo se pausa por buffer; si suena, no hay buffer
            // pendiente aunque un `stream-state` de una pista ya sustituida lo
            // haya dejado marcado.
            isBuffering.value = false;
        }
        positionSec.value = tick.positionSec;
        setPlayerCrossfadeState(tick.crossfade);
        if (tick.durationSec !== null && tick.durationSec > 0) {
            durationSec.value = tick.durationSec;
        }
        updateMediaSessionPosition();
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:tick: ${formatActionError(err)}`);
    });
    void onPlayerStreamState(state => {
        if (state.seq !== engineSeq) return;
        // #821: con una carga en vuelo `engineSeq` sigue siendo el de la pista
        // que se está sustituyendo; su `buffering` tardío dejaba el spinner
        // puesto sobre la pista nueva, que ya no lo recibe.
        if (isLoadingSource.value) return;
        // Tras el final natural el motor ya no espera datos: un `buffering`
        // tardío no puede dejar el spinner colgado (#799).
        isBuffering.value = state.buffering && !trackEnded.value;
        streamError.value = state.error ?? null;
        streamQuality.value = {
            serviceName: state.serviceName,
            qualityLabel: state.qualityLabel,
            qualityTier: state.qualityTier,
            matchMethod: state.matchMethod,
        };
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:stream-state: ${formatActionError(err)}`);
    });
    void onPlayerEnded(seq => {
        if (seq !== engineSeq) {
            if (!survivingLoad || isLoadingSource.value || seq < engineSeq) return;
            engineSeq = seq;
        }
        survivingLoad = null;
        engineState = 'stopped';
        isPlaying.value = false;
        // #799: el final natural saca a la pista de «buffering/cargando». El
        // backend decide la siguiente: mientras la abre se muestra «cargando»
        // y, si no hay nada más, `player:queue-ended` deja el estado en
        // «terminado» (con cola vacía y sin repeat ya es definitivo).
        trackEnded.value = true;
        isBuffering.value = false;
        isLoadingSource.value = false;
        awaitingNext.value = queue.value.length > 0 || repeat.value !== 'off';
        // On natural end the standard expects 'paused'. The BACKEND decides
        // the next track now (#132): if it advances, `player:advanced`
        // reinstates the playing state; if it does not (repeat off, empty
        // queue), the track stays stopped here — the UI never advances.
        setMediaSessionPlaybackState('paused');
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:ended: ${formatActionError(err)}`);
    });
    void onPlayerPrefetchState(state => {
        // #136: el backend publica si la siguiente quedó encadenada o si habrá
        // hueco (unavailable/failed). No fingimos continuidad.
        if (state.seq !== engineSeq) return;
        if (state.state !== 'queued') {
            console.info(
                `[player] gapless ${state.state}${state.entryId ? ` (${state.entryId})` : ''}` +
                    (state.error ? `: ${state.error}` : ''),
            );
        }
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:prefetch-state: ${formatActionError(err)}`);
    });
    void onPlayerAdvanced(advanced => {
        syncFromBackendAdvance(advanced);
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:advanced: ${formatActionError(err)}`);
    });
    void onPlayerQueueEnded(seq => {
        // #799: fin de cola. Normalmente es la generación de la pista terminada;
        // un relevo gapless cancelado trae una posterior (el motor se paró en
        // ella). Una anterior es de una carga ya sustituida.
        if (seq < engineSeq) return;
        engineSeq = seq;
        queueEndedSeq = seq;
        engineState = 'stopped';
        isPlaying.value = false;
        trackEnded.value = true;
        awaitingNext.value = false;
        isBuffering.value = false;
        isLoadingSource.value = false;
        setMediaSessionPlaybackState('paused');
        // #48: el backend decide el avance con SU copia de la cola. Si una
        // escritura no llegó (fallo de persistencia, o una pista añadida justo
        // al terminar la anterior), dice «fin de cola» con pistas aún visibles
        // aquí y la música se paraba. La cola de la UI manda: se repone en el
        // backend y se sigue con la siguiente.
        if (queue.value.length > 0) void recoverLostBackendQueue();
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:queue-ended: ${formatActionError(err)}`);
    });
    void onPlayerAdvanceFailed(failure => {
        // #492: el backend no pudo abrir la siguiente entrada. Antes solo
        // quedaba en su log y la UI seguía «cargando» con la cola detenida.
        if (failure.seq < engineSeq) return;
        isLoadingSource.value = false;
        awaitingNext.value = false;
        const head = queue.value[0];
        if (head && (skipFailedTracks || autoplayEntryIds.has(head.entryId))) {
            // #798: en una cola de «Reproducir desde aquí», o ante una
            // sugerencia del autoplay, la pista que no abrió se salta y la
            // reproducción sigue con la siguiente.
            void skipPastBackendFailure(failure.error);
            return;
        }
        reportEngineFailure(failure.error || 'Could not open the next track');
        useToast().error(
            'Playback stopped',
            `Could not continue to the next track${failure.error ? `: ${failure.error}` : '.'}`,
        );
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:advance-failed: ${formatActionError(err)}`);
    });
    void onPlayerQueueEntryChanged(syncQueueEntryChanged).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:queue-entry-changed: ${formatActionError(err)}`);
    });
    void onPlayerModesChanged(modes => {
        // P02 (#133): las acciones de MPRIS las ejecuta el backend. La UI sólo
        // proyecta el modo persistido; si shuffle reordenó los pendientes, el
        // orden nuevo viaja en el evento para no divergir del agregado.
        shuffle.value = !!modes.shuffle;
        if (isValidRepeat(modes.repeat) && modes.repeat !== repeat.value) {
            queueEndedSeq = null;
            repeat.value = modes.repeat;
        }
        if (Array.isArray(modes.pendingEntryIds)) {
            const byId = new Map(queue.value.map(entry => [entry.entryId, entry]));
            const reordered = modes.pendingEntryIds
                .map(entryId => byId.get(entryId))
                .filter((entry): entry is PlaybackQueueEntry => Boolean(entry));
            if (reordered.length === queue.value.length) {
                queue.value = reordered;
                if (!modes.shuffle) baseOrder = reordered.map(entry => entry.entryId);
            }
        }
    }).catch((err: unknown) => {
        console.warn(`[player] could not subscribe to player:modes-changed: ${formatActionError(err)}`);
    });
    bindMediaSessionHandlers();
}

// ---------------------------------------------------------------------------
// Playback core
// ---------------------------------------------------------------------------

function isSurvivingTick(seq: number, position: number, duration: number | null): boolean {
    if (!survivingLoad || isLoadingSource.value || seq <= engineSeq) return false;
    const sameLength = duration === null || survivingLoad.durationSec <= 0
        || Math.abs(duration - survivingLoad.durationSec) < 0.5;
    return sameLength && position >= survivingLoad.positionSec - 1;
}

/** PL-23: la carga falló; «previous» se deshace y la UI vuelve a lo que suena. */
function undoUnconfirmedPrevious(): void {
    const backs = unconfirmedBacks.reverse();
    unconfirmedBacks = [];
    if (backs.length === 0) return;
    for (const back of backs) {
        removePending(back.entryId);
        if (currentEntry.value) pushHistory(currentEntry.value);
        currentEntry.value = back;
    }
    persistCurrentEntries('undo-previous', backs.map(e => e.entryId));
}

/** Cada id pasa a actual por turno; la anterior queda archivada en el historial. */
function persistCurrentEntries(what: string, entryIds: string[]): void {
    const [first, ...rest] = entryIds;
    persistQueueWrite(what, () => rest.reduce<Promise<unknown>>(
        (chain, id) => chain.then(() => playbackQueueSetCurrentEntry(id)),
        Promise.resolve(playbackQueueSetCurrentEntry(first)),
    ));
}

function pushHistory(entry: PlaybackQueueEntry): void {
    history.value = [...history.value, { ...entry }].slice(-HISTORY_LIMIT);
}

function removePending(entryId: string): void {
    queue.value = queue.value.filter(e => e.entryId !== entryId);
    baseOrder = baseOrder.filter(id => id !== entryId);
}

/**
 * Sincroniza la proyección de la UI con un avance decidido por el backend
 * (#132): el motor ya carga la pista nueva (generación mayor), la cabeza de
 * la cola quedó consumida y la pista anterior archivada en el historial —
 * ambos los refleja aquí el agregado local. Un evento con `seq <= engineSeq`
 * es el eco de una generación ya sustituida (la UI cargó otra pista después)
 * y se descarta. Los metadatos se proyectan perezosos: la reproducción no
 * espera a la IPC de biblioteca.
 *
 * P02 (#133): en un `previous` manual la entrada avanzada sale del historial
 * y la pista que sonaba vuelve al FRENTE de los pendientes (`previousEntryId`),
 * igual que dejó el agregado el backend.
 */
async function syncFromBackendAdvance(advanced: PlayerAdvanced): Promise<void> {
    if (advanced.seq <= engineSeq) return;
    const previous = currentEntry.value;
    // #821: lo que la UI ya conoce de la entrada (cola o historial) se pinta ya;
    // esperar a `get_track_metadata` dejaba la pista anterior en pantalla (o
    // ninguna) mientras la nueva ya sonaba.
    // PL-33: en repeat one la entrada que avanza es la actual.
    const knownTrack = [...queue.value, ...history.value, ...(previous ? [previous] : [])]
        .find(entry => entry.entryId === advanced.entryId)?.track;
    engineSeq = advanced.seq;
    advancingSkips = null;
    unconfirmedBacks = [];
    survivingLoad = null;
    loadedPath = advanced.trackId > 0
        ? `backend:${advanced.trackId}`
        : `backend-entry:${advanced.entryId}`;
    engineState = 'playing';
    isPlaying.value = true;
    setMediaSessionPlaybackState('playing');
    if (mediaSessionHandlersCleared) bindMediaSessionHandlers();
    isLoadingSource.value = false;
    isBuffering.value = false;
    trackEnded.value = false;
    awaitingNext.value = false;
    consecutiveFailures = 0;
    flushSkippedNotice();
    streamQuality.value = null;
    streamError.value = null;
    error.value = null;
    positionSec.value = 0;
    durationSec.value = 0;
    if (Array.isArray(advanced.pendingEntryIds)) {
        // #644: `repeat all` reconstruyó el ciclo en el backend; historial y
        // pendientes pasan a ser los del agregado.
        const known = new Map([...history.value, ...(previous ? [previous] : []), ...queue.value]
            .map(entry => [entry.entryId, entry]));
        const pending = advanced.pendingEntryIds
            .map(entryId => known.get(entryId))
            .filter((entry): entry is PlaybackQueueEntry => Boolean(entry))
            .map(entry => ({ ...entry }));
        queue.value = pending;
        baseOrder = pending.map(entry => entry.entryId);
        history.value = [];
    } else if (advanced.previousEntryId) {
        history.value = history.value.filter(entry => entry.entryId !== advanced.entryId);
        if (previous && previous.entryId !== advanced.entryId) {
            queue.value = [previous, ...queue.value.filter(e => e.entryId !== previous.entryId)];
            baseOrder = [previous.entryId, ...baseOrder.filter(id => id !== previous.entryId)];
        }
    } else if (previous && previous.entryId !== advanced.entryId) {
        pushHistory(previous);
        removePending(advanced.entryId);
    }
    void topUpFromFeeder();
    const nextEntry: PlaybackQueueEntry = {
        entryId: advanced.entryId,
        trackId: advanced.trackId,
        serviceId: advanced.serviceId ?? null,
        serviceTrackId: advanced.serviceTrackId ?? null,
    };
    if (isProviderEntry(nextEntry)) {
        const track = knownTrack ?? providerProjection(nextEntry);
        currentEntry.value = { ...nextEntry, track };
        updateMediaSessionMetadata(track);
        return;
    }
    if (knownTrack) {
        currentEntry.value = { ...nextEntry, track: knownTrack };
        updateMediaSessionMetadata(knownTrack);
    } else {
        currentEntry.value = nextEntry;
    }
    try {
        const meta = await getTrackMetadata(advanced.trackId);
        if (advanced.seq !== engineSeq) return;
        const track = projectMetadata(meta);
        if (currentEntry.value?.entryId === advanced.entryId) {
            currentEntry.value = { ...currentEntry.value, track };
            updateMediaSessionMetadata(track);
        }
    } catch (err) {
        console.warn(`[player] metadata of advanced track ${advanced.trackId}: ${formatActionError(err)}`);
    }
}

function preserveProjection(
    previous: PlaybackQueueEntry | undefined,
    updated: PlaybackQueueEntry,
): PlaybackQueueEntry {
    return previous?.trackId === updated.trackId && previous.track
        ? { ...updated, track: previous.track }
        : updated;
}

/** Reconcilia el delta de promoción sin reordenar ni recargar el motor. */
function syncQueueEntryChanged(dto: PlaybackQueueEntryDto): void {
    const updated = mapQueueEntry(dto);
    queue.value = queue.value.map(entry => entry.entryId === updated.entryId
        ? preserveProjection(entry, updated)
        : entry);
    history.value = history.value.map(entry => entry.entryId === updated.entryId
        ? preserveProjection(entry, updated)
        : entry);
    const previous = currentEntry.value;
    if (!previous || previous.entryId !== updated.entryId) return;
    const promoted = previous.trackId === 0 && updated.trackId > 0;
    currentEntry.value = promoted
        ? {
            ...updated,
            track: previous.track && previous.track.id > 0 ? previous.track : {
                id: updated.trackId,
                title: `Track #${updated.trackId}`,
                artist: '',
                album: null,
                coverUrl: null,
            },
        }
        : preserveProjection(previous, updated);
    if (!promoted) return;
    void getTrackMetadata(updated.trackId).then(meta => {
        const currentEntryNow = currentEntry.value;
        if (currentEntryNow?.entryId !== updated.entryId || currentEntryNow.trackId !== updated.trackId) {
            return;
        }
        const track = projectMetadata(meta);
        currentEntry.value = { ...currentEntryNow, track };
        updateMediaSessionMetadata(track);
    }).catch((err: unknown) => {
        console.warn(`[player] metadata of promoted track ${updated.trackId}: ${formatActionError(err)}`);
    });
}

/**
 * Result of `ensureProjection` for a pending entry without a projection:
 * the validated track, 'dead' (ID gone → discard on the fly) or 'error'
 * (unclassifiable failure → keep the head and stop advancing).
 */
type ProjectionResult = PlayerTrack | 'dead' | 'error';

async function ensureProjection(entry: PlaybackQueueEntry): Promise<ProjectionResult> {
    if (entry.track) return entry.track;
    if (isProviderEntry(entry)) {
        entry.track = providerProjection(entry);
        return entry.track;
    }
    try {
        const meta = await getTrackMetadata(entry.trackId);
        entry.track = projectMetadata(meta);
        return entry.track;
    } catch (err) {
        return isDefinitiveLibraryError(formatActionError(err)) ? 'dead' : 'error';
    }
}

/**
 * Resolves the source (always fresh: grants and URLs are never reused), loads
 * it into the native engine and starts playback. A same-file reload is safe:
 * `player_load_track` always restarts the engine from zero (never inherits an
 * element's latent 'ended' loop). Returns:
 * - 'played'  → the engine is playing; the caller commits the state.
 * - 'failed'  → resolve/load failure; `error` carries the message, state untouched.
 * - 'aborted' → the continuation became stale (stop()/new transition); it
 *               touches no state, reports no error.
 */
async function resolveAndPlay(entry: PlaybackQueueEntry, transition: Transition): Promise<'played' | 'failed' | 'aborted'> {
    const provider = isProviderEntry(entry);
    const track = provider ? providerProjection(entry) : entry.track;
    if (!track) {
        reportEngineFailure(new Error('La entrada no tiene metadatos para reproducir'));
        return 'failed';
    }
    isLoadingSource.value = true;
    trackEnded.value = false;
    awaitingNext.value = false;
    const previousQuality = streamQuality.value;
    streamQuality.value = null;
    streamError.value = null;
    isBuffering.value = false;
    try {
        const result = provider
            ? await playerLoadQueueEntry(entry.entryId, true, effectiveEngineVolume())
            : await playerLoadTrack(entry.trackId, true, effectiveEngineVolume());
        if (transition.aborted) return 'aborted';
        engineSeq = result.seq;
        loadedPath = provider
            ? (result.stream ? `provider-stream:${entry.entryId}` : `provider:${entry.entryId}`)
            : (result.stream ? `stream:${entry.trackId}` : `track:${entry.trackId}`);
        streamQuality.value = result.stream
            ? {
                serviceName: result.stream.serviceName,
                qualityLabel: result.stream.qualityLabel,
                qualityTier: result.stream.qualityTier,
                matchMethod: result.stream.matchMethod,
            }
            : null;
        engineState = 'playing';
        isPlaying.value = true;
        unconfirmedBacks = [];
        survivingLoad = null;
        consecutiveFailures = 0;
        setMediaSessionPlaybackState('playing');
        positionSec.value = 0;
        durationSec.value = result.durationSec ?? 0;
        // Metadata once playback start is confirmed. If stop()
        // unregistered the MediaSession handlers, re-register them here: the
        // initial bind from bindEngineEvents does not repeat (module guard) and
        // without this re-bind PlayPause/Next/Prev via media key or D-Bus/MPRIS
        // did nothing after the first stop().
        if (mediaSessionHandlersCleared) bindMediaSessionHandlers();
        updateMediaSessionMetadata(track);
        return 'played';
    } catch (err) {
        // Un avance del backend o de MPRIS pudo tomar el relevo sin abortar la
        // transición de la UI: no es un fallo que contar.
        if (transition.aborted || isReplacedLoad(formatActionError(err))) return 'aborted';
        reportEngineFailure(err);
        if (loadedPath !== null) {
            survivingLoad = { positionSec: positionSec.value, durationSec: durationSec.value };
            streamQuality.value = previousQuality;
            undoUnconfirmedPrevious();
        }
        return 'failed';
    } finally {
        if (!transition.aborted) isLoadingSource.value = false;
    }
}

type AdvanceResult = 'played' | 'stopped' | 'empty';

/** La entrada ya suena: ella (y las saltadas antes) salen de pendientes. */
function commitAdvance(skippedIds: string[], entry: PlaybackQueueEntry, track: PlayerTrack): void {
    const consumed = queue.value.filter(e => skippedIds.includes(e.entryId));
    consumed.push({ ...entry, track });
    for (const item of consumed) {
        removePending(item.entryId);
        if (currentEntry.value) pushHistory(currentEntry.value);
        currentEntry.value = item;
    }
    // El agregado del backend hace cada transición completa de una vez: cabeza
    // consumida, current anterior → historial y posición a 0.
    persistCurrentEntries('set-current', consumed.map(e => e.entryId));
    void topUpFromFeeder();
}

/** Un «next» o «previous» que no abrió no cambia nada: se dice por qué. */
function noticeLoadFailure(): void {
    if (loadedPath !== null) useToast().error('Could not play the track', error.value ?? undefined);
}

/**
 * Advances by consuming the head of the queue. The head is NOT removed until
 * resolution and startup succeed; IDs that disappeared are discarded on the
 * fly and an unclassifiable failure keeps the head and stops advancing.
 *
 * PL-24: `skips` son las pulsaciones de «next» acumuladas mientras la cabeza
 * cargaba: se abre la entrada que hay esas posiciones más allá.
 */
async function advanceFromHead(transition: Transition, skips = 0): Promise<AdvanceResult> {
    while (queue.value.length > 0) {
        const index = Math.min(skips, queue.value.length - 1);
        const entry = queue.value[index];
        const skippedIds = queue.value.slice(0, index).map(e => e.entryId);
        const proj = await ensureProjection(entry);
        if (transition.aborted) return 'stopped';
        if (proj === 'dead') {
            removePending(entry.entryId);
            continue;
        }
        if (proj === 'error') {
            error.value = `Could not validate track ${entry.trackId} in the queue`;
            return 'stopped';
        }
        error.value = null;
        const outcome = await resolveAndPlay(entry, transition);
        if (transition.aborted || outcome === 'aborted') return 'stopped';
        if (outcome === 'failed' && (skipFailedTracks || autoplayEntryIds.has(entry.entryId))) {
            // #798: la pista no se pudo abrir; se descarta de la cola y se
            // prueba la siguiente, con tope de fallos seguidos.
            const capReached = noteSkippedTrack(proj.title);
            removePending(entry.entryId);
            persistQueueWrite('remove', () => playbackQueueRemove(entry.entryId));
            if (capReached) {
                flushSkippedNotice(true);
                return 'stopped';
            }
            continue;
        }
        if (outcome !== 'played') {
            noticeLoadFailure();
            return 'stopped';
        }
        commitAdvance(skippedIds, entry, proj);
        return 'played';
    }
    return 'empty';
}

/** PL-55: «Play now» carga esa entrada sin reordenar la cola. */
async function playEntryNow(entryId: string): Promise<void> {
    const entry = queue.value.find(e => e.entryId === entryId);
    if (!entry) return;
    const transition = beginTransition();
    bindEngineEvents();
    const proj = await ensureProjection(entry);
    if (transition.aborted) return;
    if (proj === 'dead') {
        removeEntry(entryId);
        return;
    }
    if (proj === 'error') {
        error.value = `Could not validate track ${entry.trackId} in the queue`;
        return;
    }
    error.value = null;
    const outcome = await resolveAndPlay(entry, transition);
    if (transition.aborted) return;
    if (outcome === 'played') commitAdvance([], entry, proj);
    else if (outcome === 'failed') noticeLoadFailure();
}

/**
 * What happens when a MANUAL advance (next with an empty queue) runs out of
 * pending entries: only `repeat all` rebuilds the cycle there. The natural
 * end of a track — with every repeat mode and the shuffle order — is resolved
 * by the backend since #132; the UI never advances on `ended`.
 */
async function handleExhausted(transition: Transition): Promise<void> {
    if (repeat.value === 'all') {
        // Rebuilds the cycle from the live entries (history in playback
        // order + current). Walking a full cycle plays every entry
        // once, so keeping the LAST occurrence per entryId
        // returns the cycle order and avoids duplicates accumulated across
        // rounds. With shuffle off that order matches the base order; with
        // shuffle on the pending entries are re-shuffled.
        const cycleRaw: PlaybackQueueEntry[] = [...history.value];
        if (currentEntry.value) cycleRaw.push({ ...currentEntry.value });
        if (cycleRaw.length === 0) return;
        const lastIndexOf = new Map<string, number>();
        cycleRaw.forEach((e, i) => lastIndexOf.set(e.entryId, i));
        let pend = cycleRaw.filter((e, i) => lastIndexOf.get(e.entryId) === i);
        if (shuffle.value) pend = shuffled(pend);
        queue.value = pend.map(e => ({ ...e }));
        baseOrder = pend.map(e => e.entryId);
        history.value = [];
        await advanceFromHead(transition);
    }
    // repeat off (or manual next() with no pending entries): no-op.
}

async function advanceTrack(skips = 0): Promise<void> {
    const transition = beginTransition();
    bindEngineEvents();
    advancingSkips = skips;
    const result = await advanceFromHead(transition, skips);
    if (transition.aborted) return;
    advancingSkips = null;
    flushSkippedNotice();
    if (result !== 'empty') return;
    await handleExhausted(transition);
}

let recoveringLostQueue = false;

/**
 * #48: el backend terminó la cola pero la UI aún tiene pendientes. Vuelve a
 * escribir los pendientes de biblioteca en el backend (con sus identidades
 * nuevas, para que el siguiente avance automático los vea) y avanza desde la
 * UI. Una cola con entradas efímeras de proveedor no se reescribe: se avanza
 * sin tocarla.
 */
async function recoverLostBackendQueue(): Promise<void> {
    if (recoveringLostQueue) return;
    recoveringLostQueue = true;
    try {
        console.warn(`[player] backend ended the queue with ${queue.value.length} pending in the UI; continuing from the UI queue`);
        const pending = queue.value;
        if (pending.length > 0 && !pending.some(isProviderEntry)) {
            try {
                await playbackQueueClear();
                const ids = await playbackQueueEnqueue(pending.map(e => e.trackId), false);
                const renamed = new Map<string, string>();
                pending.forEach((entry, i) => { if (ids[i]) renamed.set(entry.entryId, ids[i]); });
                for (const [oldId, newId] of renamed) {
                    if (autoplayEntryIds.delete(oldId)) autoplayEntryIds.add(newId);
                }
                queue.value = queue.value.map(entry => {
                    const id = renamed.get(entry.entryId);
                    return id ? { ...entry, entryId: id } : entry;
                });
                baseOrder = baseOrder.map(id => renamed.get(id) ?? id);
            } catch (err) {
                console.warn(`[player] could not restore the queue in the backend: ${formatActionError(err)}`);
            }
        }
        if (queue.value.length > 0) await advanceTrack();
    } finally {
        recoveringLostQueue = false;
    }
}

/**
 * El backend no pudo abrir la cabeza de la cola (`player:advance-failed`) en
 * una cola de «Reproducir desde aquí»: la descarta y sigue por la UI, que ya
 * salta fallos con el mismo tope.
 */
async function skipPastBackendFailure(message: string): Promise<void> {
    const head = queue.value[0];
    if (!head) return;
    const capReached = noteSkippedTrack(head.track?.title ?? `Track #${head.trackId}`);
    removePending(head.entryId);
    persistQueueWrite('remove', () => playbackQueueRemove(head.entryId));
    if (capReached) {
        flushSkippedNotice(true);
        reportEngineFailure(message || 'Could not open the next track');
        return;
    }
    await advanceTrack();
}

/** Immediate playback of a specific track (the previous one moves to the history). */
async function playTrack(track: PlayerTrack): Promise<void> {
    const transition = beginTransition();
    bindEngineEvents();
    error.value = null;
    const entry: PlaybackQueueEntry = { entryId: uuidV4(), trackId: track.id, track };
    const outcome = await resolveAndPlay(entry, transition);
    if (transition.aborted) return;
    if (outcome === 'failed') {
        throw new Error(error.value ?? 'Could not play the track');
    }
    if (outcome === 'played') {
        if (currentEntry.value) pushHistory(currentEntry.value);
        currentEntry.value = entry;
        persistQueueWrite('set-current', () => playbackQueueSetCurrent(entry.entryId, track.id));
    }
}

/**
 * Resumes engine playback (shared by playIdle/toggle). The listen session is
 * owned by the backend (#132): the restored position never credits previous
 * listening time because the backend accumulator starts at 0 per load.
 */
async function resumeEngine(): Promise<void> {
    await playerResume();
    engineState = 'playing';
    isPlaying.value = true;
    trackEnded.value = false;
    setMediaSessionPlaybackState('playing');
}

/**
 * `play()` with no arguments: resume, restart the track that already ended,
 * or start the first pending entry of a restored queue.
 */
async function playIdle(): Promise<void> {
    if (loadedPath !== null) {
        if (engineState === 'playing') return;
        if (engineState === 'paused') {
            try {
                await resumeEngine();
            } catch (err) {
                reportEngineFailure(err);
            }
            return;
        }
        // Stopped with a loaded track: it reached the end; play restarts it
        // (the HTML5 element did the same: play() after 'ended' seeks to 0).
        if (currentEntry.value) {
            const transition = beginTransition();
            await resolveAndPlay(currentEntry.value, transition);
        }
        return;
    }
    if (queue.value.length > 0) {
        await advanceTrack();
    }
}

/**
 * `play(track)` plays that track; `play()` resumes or starts the first
 * pending entry (plan rule: play/MediaSession-play with current == null and a
 * restored queue starts the first pending entry; `pause` without src is a no-op and
 * `toggle` remains a no-op without src).
 */
async function play(track?: PlayerTrack): Promise<void> {
    if (track) return playTrack(track);
    return playIdle();
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/**
 * Encola uno o varios tracks en una sola llamada IPC y devuelve la identidad
 * de cada entrada: el backend las genera al persistir (#131); si la
 * persistencia falla o devuelve menos identidades que pistas, las faltantes
 * viven en memoria con identidad local (degradación, nunca bloquea la cola).
 */
async function enqueueEntries(tracks: PlayerTrack[], atFront: boolean): Promise<PlaybackQueueEntry[]> {
    if (tracks.length === 0) return [];
    let ids: string[] | null = null;
    try {
        ids = await enqueueSerializedQueueWrite(() =>
            playbackQueueEnqueue(tracks.map(t => t.id), atFront),
        );
        const missing = ids.length < tracks.length || tracks.some((_, i) => !ids![i]);
        if (missing) {
            console.warn(
                `[player] enqueue returned ${ids.length} ids for ${tracks.length} tracks; using local ids for remainder`,
            );
        }
    } catch (err) {
        console.warn(`[player] enqueue not persisted: ${formatActionError(err)}`);
    }
    return tracks.map((track, i) => ({
        entryId: ids && ids[i] ? ids[i] : uuidV4(),
        trackId: track.id,
        track,
    }));
}

async function playNext(track: PlayerTrack): Promise<QueueOutcome> {
    if (loadedPath === null) {
        await playTrack(track);
        return 'started';
    }
    const [entry] = await enqueueEntries([track], true);
    queue.value = [entry, ...queue.value];
    baseOrder = [entry.entryId, ...baseOrder];
    return 'queued';
}

async function enqueueMany(tracks: PlayerTrack[]): Promise<QueueOutcome> {
    if (tracks.length === 0) return 'queued';
    if (loadedPath === null) {
        await playTrack(tracks[0]);
        const rest = tracks.slice(1);
        if (rest.length > 0) {
            const entries = await enqueueEntries(rest, false);
            dropAutoplayEntries();
            queue.value = [...queue.value, ...entries];
            baseOrder = [...baseOrder, ...entries.map(e => e.entryId)];
        }
        return 'started';
    }
    const entries = await enqueueEntries(tracks, false);
    dropAutoplayEntries();
    queue.value = [...queue.value, ...entries];
    baseOrder = [...baseOrder, ...entries.map(e => e.entryId)];
    return 'queued';
}

async function enqueue(track: PlayerTrack): Promise<QueueOutcome> {
    return enqueueMany([track]);
}

/**
 * Ítem del catálogo que todavía no vive en la biblioteca. La cola lo guarda
 * como entrada efímera (#134): `service_id` + `service_track_id`, sin crear
 * `Track` ni `TrackSource`. La proyección es solo para pintar la cola antes de
 * que la promoción resuelva metadatos.
 */
export interface ProviderPlayableItem {
    serviceId: number;
    serviceTrackId: string;
    title: string;
    artist?: string | null;
    album?: string | null;
    coverUrl?: string | null;
}

function providerEntryProjection(item: ProviderPlayableItem): PlayerTrack {
    return {
        id: 0,
        title: item.title,
        artist: item.artist ?? '',
        album: item.album ?? null,
        coverUrl: item.coverUrl ?? null,
    };
}

async function enqueueProviderEntry(
    item: ProviderPlayableItem,
    atFront: boolean,
): Promise<PlaybackQueueEntry> {
    const entryId = await playbackQueueEnqueueProviderItem(
        item.serviceId,
        item.serviceTrackId,
        atFront,
    );
    rememberProviderTrack(item.serviceId, item.serviceTrackId, providerEntryProjection(item));
    return {
        entryId,
        trackId: 0,
        serviceId: item.serviceId,
        serviceTrackId: item.serviceTrackId,
        track: providerEntryProjection(item),
    };
}

/** Reproduce un ítem del proveedor por su identidad efímera. */
async function playProviderItem(item: ProviderPlayableItem): Promise<void> {
    const transition = beginTransition();
    bindEngineEvents();
    error.value = null;
    let entry: PlaybackQueueEntry;
    try {
        entry = await enqueueProviderEntry(item, false);
    } catch (err) {
        error.value = formatActionError(err);
        throw new Error(error.value);
    }
    const outcome = await resolveAndPlay(entry, transition);
    if (transition.aborted) return;
    // Reemplazada por un avance del backend: la efímera no queda pendiente.
    if (outcome === 'aborted') persistQueueWrite('remove', () => playbackQueueRemove(entry.entryId));
    if (outcome === 'failed') {
        // El motor resuelve la efímera por su fila de cola: si no arrancó, la
        // entrada pendiente no debe quedarse huérfana.
        persistQueueWrite('remove', () => playbackQueueRemove(entry.entryId));
        throw new Error(error.value ?? 'Could not play the provider item');
    }
    if (outcome === 'played') {
        if (currentEntry.value) pushHistory(currentEntry.value);
        currentEntry.value = entry;
        persistQueueWrite('set-current', () => playbackQueueSetCurrentEntry(entry.entryId));
    }
}

/**
 * Encola un ítem del proveedor. Sin nada cargado arranca la reproducción,
 * igual que `enqueue` con una pista de biblioteca; si ya suena algo, respeta
 * la cola y no la interrumpe.
 */
async function enqueueProvider(item: ProviderPlayableItem): Promise<QueueOutcome> {
    if (loadedPath === null) {
        await playProviderItem(item);
        return 'started';
    }
    const entry = await enqueueProviderEntry(item, false);
    dropAutoplayEntries();
    queue.value = [...queue.value, entry];
    baseOrder = [...baseOrder, entry.entryId];
    return 'queued';
}

/**
 * Plays the first track of the list and queues the rest **in their order**
 * (fixes the inversion that chaining playNext front-inserts caused).
 * Opens a new cycle: history and base order start clean. If the first
 * track fails to resolve, the previous state stays intact and `error` carries
 * the message.
 *
 * `skipFailures` (#798, «Reproducir desde aquí»): una pista que no se puede
 * abrir se salta en lugar de detener la reproducción, con un tope de
 * `MAX_CONSECUTIVE_PLAY_FAILURES` seguidas; `loadMore` pide las ventanas
 * siguientes de la consulta para no cargar toda la biblioteca de una vez.
 */
async function loadReplacementQueue(
    allTracks: PlayerTrack[],
    options: { skipFailures?: boolean; loadMore?: QueueFeeder } = {},
): Promise<void> {
    if (!Array.isArray(allTracks) || allTracks.length === 0) return;
    const transition = beginTransition();
    bindEngineEvents();
    error.value = null;
    const skipFailures = options.skipFailures === true;
    consecutiveFailures = 0;
    skippedTitles = [];
    let startIndex = 0;
    let firstEntry: PlaybackQueueEntry;
    let outcome: 'played' | 'failed' | 'aborted';
    for (;;) {
        firstEntry = {
            entryId: uuidV4(),
            trackId: allTracks[startIndex].id,
            track: allTracks[startIndex],
        };
        outcome = await resolveAndPlay(firstEntry, transition);
        if (transition.aborted) return;
        if (outcome !== 'failed' || !skipFailures) break;
        const capReached = noteSkippedTrack(allTracks[startIndex].title);
        startIndex += 1;
        if (capReached) {
            flushSkippedNotice(true);
            throw new Error(error.value ?? 'Could not play the track');
        }
        if (startIndex >= allTracks.length) {
            // Todas las pistas de la ventana fallaron y no hay más que probar.
            flushSkippedNotice();
            throw new Error(error.value ?? 'Could not play the track');
        }
        error.value = null;
    }
    if (outcome === 'failed') {
        throw new Error(error.value ?? 'Could not play the track');
    }
    if (outcome !== 'played') return;
    flushSkippedNotice();
    const tracks = allTracks.slice(startIndex);
    // Ciclo nuevo: se piden las identidades de las pendientes AL BACKEND para
    // que las entradas locales y las persistidas compartan entry_id. El
    // orden en el backend importa: primero el current nuevo (archiva el
    // current anterior en el historial), después se vacían pendientes e
    // historial y se encola el resto. Un fallo de persistencia degrada a
    // identidades locales (la cola suena igual; solo se pierde la copia en
    // SQLite de esta reconstrucción).
    const currentEntryId = firstEntry.entryId;
    let ids: string[] | null = null;
    // Lo que la cola anterior tenga sin enviar se descarta, y lo que se escriba
    // a partir de ahora va detrás de este reemplazo. No se espera a lo anterior:
    // una escritura lenta no puede detener el cambio de cola.
    queueGeneration += 1;
    const persisted = (async () => {
        // Entre paso y paso: si otra reproducción tomó el relevo, no se sigue.
        await playbackQueueSetCurrent(currentEntryId, tracks[0].id);
        if (transition.aborted) return;
        await playbackQueueClear();
        if (transition.aborted) return;
        await playbackHistoryClear();
        if (transition.aborted) return;
        ids = tracks.length > 1
            ? await playbackQueueEnqueue(
                tracks.slice(1).map(t => t.id),
                false,
            )
            : [];
    })();
    queueWriteChain = persisted.catch(() => {});
    try {
        await persisted;
    } catch (err) {
        console.warn(`[player] queue replacement not persisted: ${formatActionError(err)}`);
    }
    // Mientras se persistía, otra reproducción pudo tomar el relevo (p. ej. un
    // Shuffle seguido de un clic en otra fila): esta ya no debe pisar su cola.
    if (transition.aborted) return;
    skipFailedTracks = skipFailures;
    queueFeeder = options.loadMore ?? null;
    const rest: PlaybackQueueEntry[] = tracks.slice(1).map((t, i) => ({
        entryId: ids && ids[i] ? ids[i] : uuidV4(),
        trackId: t.id,
        track: t,
    }));
    const ordered = shuffle.value ? shuffled(rest) : rest;
    history.value = [];
    queue.value = ordered;
    // El orden base es el PRE-permutación (apagar shuffle lo restaura); la
    // permutación vigente es la que se persiste en el backend.
    baseOrder = rest.map(e => e.entryId);
    if (ids !== null && shuffle.value && ordered.length > 0) {
        // Enqueue the shuffle permutation before topUpFromFeeder appends more
        // entries to SQLite, preventing QueueReorderMismatch.
        persistQueueWrite('reorder-shuffle', () => playbackQueueReorder(ordered.map(e => e.entryId)));
    }
    currentEntry.value = { entryId: currentEntryId, trackId: tracks[0].id, track: tracks[0] };
    void topUpFromFeeder();
}

async function replaceQueueAndPlay(
    allTracks: PlayerTrack[],
    options: { skipFailures?: boolean; loadMore?: QueueFeeder } = {},
): Promise<void> {
    queueReplacements.value += 1;
    try {
        await loadReplacementQueue(allTracks, options);
    } finally {
        queueReplacements.value -= 1;
    }
}

/**
 * «Reproducir desde aquí» (#798): reproduce `tracks[0]` y encola el resto en
 * su orden. Si una pista falla se salta a la siguiente (tope de fallos
 * seguidos) y `loadMore` va pidiendo las ventanas siguientes de la consulta.
 */
function playFrom(tracks: PlayerTrack[], options: PlayFromOptions = {}): Promise<void> {
    return replaceQueueAndPlay(tracks, { skipFailures: true, loadMore: options.loadMore });
}

function clearQueue(): void {
    // Pending entries only: the current track is never touched.
    autoplayHeldFor = currentEntry.value?.entryId ?? null;
    autoplayEntryIds.clear();
    queue.value = [];
    baseOrder = [];
    queueFeeder = null;
    persistQueueWrite('clear', () => playbackQueueClear());
}

function removeEntry(entryId: string): void {
    // Quitar a mano la última pendiente es pedir que la cola termine ahí.
    if (queue.value.length === 1) autoplayHeldFor = currentEntry.value?.entryId ?? null;
    removePending(entryId);
    persistQueueWrite('remove', () => playbackQueueRemove(entryId));
}

function moveEntry(entryId: string, toIndex: number): void {
    const from = queue.value.findIndex(e => e.entryId === entryId);
    if (from === -1) return;
    const clamped = Math.max(0, Math.min(Math.trunc(toIndex), queue.value.length - 1));
    const next = [...queue.value];
    const [moved] = next.splice(from, 1);
    next.splice(clamped, 0, moved);
    queue.value = next;
    // Manual reordering sets the new base (turning shuffle off respects it).
    baseOrder = next.map(e => e.entryId);
    persistQueueWrite('reorder', () => playbackQueueReorder(next.map(e => e.entryId)));
}

function next(): void {
    // next() ignores repeat-one: it jumps to the pending entries; with the queue exhausted,
    // repeat 'all' rebuilds and plays, and 'off'/'one' are no-ops.
    // PL-24: con una carga de «next» en vuelo, cada pulsación salta una más.
    void advanceTrack(advancingSkips === null
        ? 0
        : Math.min(advancingSkips + 1, Math.max(0, queue.value.length - 1)));
}

async function previous(): Promise<void> {
    bindEngineEvents();
    // Con otro «previous» aún cargando, la posición es la de la pista anterior.
    if (currentEntry.value && positionSec.value > 3 && unconfirmedBacks.length === 0) {
        seek(0);
        return;
    }
    const transition = beginTransition();
    while (history.value.length > 0) {
        const entry = history.value[history.value.length - 1];
        history.value = history.value.slice(0, -1);
        const proj = await ensureProjection(entry);
        if (transition.aborted) return;
        if (proj === 'dead') continue;
        if (proj === 'error') {
            error.value = `Could not validate track ${entry.trackId} in the history`;
            return;
        }
        error.value = null;
        // The track left behind returns to the front of the pending entries.
        if (currentEntry.value) {
            const back = currentEntry.value;
            unconfirmedBacks.push(back);
            queue.value = [back, ...queue.value];
            baseOrder = [back.entryId, ...baseOrder.filter(id => id !== back.entryId)];
        }
        currentEntry.value = { ...entry, track: proj };
        // La pista que sonaba vuelve al frente de pendientes y la histórica pasa
        // a actual: misma transición persistida que el `previous` de MPRIS y,
        // como allí, ANTES de cargar: la carga lanza el prefetch gapless, que
        // lee los pendientes del agregado (#684).
        try {
            await playbackQueueReturnToPendingAndSetCurrentEntry(entry.entryId);
        } catch (err) {
            console.warn(`[player] persisting queue failed (previous): ${formatActionError(err)}`);
        }
        if (transition.aborted) return;
        if (await resolveAndPlay(entry, transition) === 'failed') noticeLoadFailure();
        return;
    }
    // No history: back to the start of the loaded track. With nothing loaded
    // there is nothing to rewind (the engine rejects the seek): the e2e
    // explorer pressed «previous» on an idle player and got that error.
    if (loadedPath !== null) seek(0);
}

async function retryCurrent(): Promise<void> {
    const entry = currentEntry.value;
    if (!entry) return;
    const transition = beginTransition();
    bindEngineEvents();
    error.value = null;
    streamError.value = null;
    const proj = await ensureProjection(entry);
    if (transition.aborted) return;
    if (proj === 'dead' || proj === 'error') {
        error.value = `Could not validate track ${entry.trackId}`;
        return;
    }
    const resolvedEntry = currentEntry.value?.entryId === entry.entryId
        ? { ...entry, track: proj }
        : entry;
    if (currentEntry.value?.entryId === entry.entryId) {
        currentEntry.value = resolvedEntry;
    }
    await resolveAndPlay(resolvedEntry, transition);
}

function toggle(): void {
    if (loadedPath === null) {
        if (currentEntry.value) void retryCurrent();
        return;
    }
    if ((error.value || streamError.value) && currentEntry.value) {
        void retryCurrent();
        return;
    }
    if (engineState === 'playing') {
        pausePlayback();
        return;
    }
    // Paused: resume. Stopped (ended): restart. playIdle handles both.
    void playIdle();
}

function pausePlayback(): void {
    // Only when actually playing: after 'ended' this was a no-op too.
    if (engineState !== 'playing') return;
    engineState = 'paused';
    isPlaying.value = false;
    // #821: la pausa del usuario manda sobre el buffer (el backend deja de
    // reanudar por buffer, pero no avisa): «en pausa», no «buffering».
    isBuffering.value = false;
    setMediaSessionPlaybackState('paused');
    void playerPause()
        .then(() => {
            const pos = positionSec.value;
            persistQueueWrite('position', () => playbackStateSetPosition(pos));
        })
        .catch((err: unknown) => {
            // A failed pause is corrected by the next tick (ticks self-heal state).
            reportEngineFailure(err);
        });
}

function stop(): void {
    // Aborta la transición en curso (las cargas que lleguen tarde no tocan el
    // estado); la siguiente acción abre una transición nueva.
    if (activeTransition) activeTransition.aborted = true;
    activeTransition = null;
    playbackRequestSeq += 1;
    void playerStop().catch(() => {
        // Without a loaded track it is a no-op; IPC failure is unrecoverable anyway.
    });
    loadedPath = null;
    engineSeq = 0;
    engineState = 'stopped';
    isPlaying.value = false;
    currentEntry.value = null;
    positionSec.value = 0;
    durationSec.value = 0;
    error.value = null;
    isBuffering.value = false;
    streamQuality.value = null;
    streamError.value = null;
    queue.value = [];
    baseOrder = [];
    history.value = [];
    trackEnded.value = false;
    awaitingNext.value = false;
    unconfirmedBacks = [];
    survivingLoad = null;
    resetSkipSession();
    clearMediaSession();
    isLoadingSource.value = false;
    persistQueueWrite('reset', () => playbackStateReset());
}

function seek(sec: number): void {
    if (!Number.isFinite(sec)) return;
    const max = durationSec.value > 0 ? durationSec.value : Number.MAX_SAFE_INTEGER;
    const clamped = Math.min(Math.max(0, sec), max);
    positionSec.value = clamped;
    if (survivingLoad) survivingLoad.positionSec = clamped;
    updateMediaSessionPosition();
    // Seek persistence is explicit here: the engine emits no 'seeked' event.
    void playerSeek(clamped)
        .then(() => {
            persistQueueWrite('position', () => playbackStateSetPosition(clamped));
        })
        .catch((err: unknown) => {
            reportEngineFailure(err);
        });
}

function setRate(rate: number): void {
    if (!Number.isFinite(rate) || rate <= 0) return;
    playbackRate.value = rate;
    void playerSetRate(rate).catch((err: unknown) => {
        reportEngineFailure(err);
    });
}

/** `persist: false` mientras se arrastra el control: se guarda al soltar. */
function setVolume(v: number, { persist = true }: { persist?: boolean } = {}): void {
    volume.value = clampVolume(v);
    void playerSetVolume(effectiveEngineVolume()).catch(() => {
        // Before the first load there is no engine yet; the load applies the volume.
    });
    if (persist) {
        const vol = volume.value;
        const isMuted = muted.value;
        persistQueueWrite('volume', () => playbackStateSetVolume(vol, isMuted));
    }
}

function setMuted(m: boolean): void {
    muted.value = !!m;
    void playerSetVolume(effectiveEngineVolume()).catch(() => {
        // Before the first load there is no engine yet; the load applies the volume.
    });
    const vol = volume.value;
    const isMuted = muted.value;
    persistQueueWrite('volume', () => playbackStateSetVolume(vol, isMuted));
}

function toggleShuffle(): void {
    if (shuffle.value) {
        // Turning shuffle off restores the base order of the pending entries: the
        // shuffle is not kept.
        shuffle.value = false;
        const byId = new Map(queue.value.map(e => [e.entryId, e]));
        const restored: PlaybackQueueEntry[] = [];
        const seen = new Set<string>();
        for (const id of baseOrder) {
            const e = byId.get(id);
            if (e && !seen.has(id)) {
                restored.push(e);
                seen.add(id);
            }
        }
        // Preserve any pending entry not yet listed in baseOrder so the
        // restored list stays a complete permutation of SQLite pending rows.
        for (const e of queue.value) {
            if (!seen.has(e.entryId)) {
                restored.push(e);
                seen.add(e.entryId);
            }
        }
        queue.value = restored;
        baseOrder = restored.map(e => e.entryId);
        const ids = restored.map(e => e.entryId);
        persistQueueWrite('reorder', () => playbackQueueReorder(ids));
    } else {
        // Turning shuffle on permutes the pending entries; the pre-shuffle base order
        // is kept so it can be restored. The permuted order is what persists: the
        // backend stores the queue as it plays now.
        shuffle.value = true;
        queue.value = shuffled(queue.value);
        const ids = queue.value.map(e => e.entryId);
        persistQueueWrite('reorder', () => playbackQueueReorder(ids));
    }
    const nextShuffle = shuffle.value;
    const nextRepeat = repeat.value;
    persistQueueWrite('modes', () => playbackStateSetModes(nextShuffle, nextRepeat));
}

function cycleRepeat(): void {
    queueEndedSeq = null;
    repeat.value = repeat.value === 'off' ? 'all' : repeat.value === 'all' ? 'one' : 'off';
    const nextShuffle = shuffle.value;
    const nextRepeat = repeat.value;
    persistQueueWrite('modes', () => playbackStateSetModes(nextShuffle, nextRepeat));
}

// ---------------------------------------------------------------------------
// Lazy restore after a restart
// ---------------------------------------------------------------------------

let restoreStarted = false;

/**
 * Restores the persisted state from the BACKEND (SQLite, #131). It is only
 * invoked explicitly (the status bar player on mount); importing the module
 * fires no invokes and no playback. As part of the migration the old
 * localStorage key `syncify.playerState.v1` is discarded without migration.
 * Resolves the source again by entry identity (never reuses paths or stream
 * URLs) and loads it into the engine PAUSED at the saved position:
 * reading the saved state plays nothing and the restored position does not
 * credit previous listening time.
 */
async function restoreFromPersistence(): Promise<void> {
    if (restoreStarted) return;
    restoreStarted = true;
    bindEngineEvents();
    // Descarte del esquema antiguo de reproducción en localStorage: no se
    // migra nada, la fuente de verdad pasa a ser la BD del backend.
    try {
        localStorage.removeItem(LEGACY_STORAGE_KEY);
    } catch {
        // Storage unavailable: nothing to clean.
    }
    const snap = await Promise.resolve(getPlaybackQueueSnapshot()).catch((err: unknown) => {
        console.warn(`[player] queue restore failed: ${formatActionError(err)}`);
        return null;
    });
    if (!snap || typeof snap !== 'object') return;

    // Una instantánea malformada (lista ausente) no revienta el arranque: se
    // reponen las listas vacías y el resto de campos con defaults seguros.
    const pending = Array.isArray(snap.pending) ? snap.pending : [];
    const historyRows = Array.isArray(snap.history) ? snap.history : [];
    shuffle.value = !!snap.shuffle;
    repeat.value = isValidRepeat(snap.repeat) ? snap.repeat : 'off';
    volume.value = clampVolume(snap.volume);
    muted.value = !!snap.muted;
    // Un volumen guardado a 0 deja la app muda sin pista visible (#735):
    // arranca a 100 % y se persiste; el mute explícito sí se respeta.
    if (volume.value === 0) {
        volume.value = 1;
        const vol = volume.value;
        const isMuted = muted.value;
        persistQueueWrite('volume', () => playbackStateSetVolume(vol, isMuted));
    }
    const storedSuggestions = new Set(storedAutoplayEntryIds());
    queue.value = pending.map(mapQueueEntry);
    baseOrder = pending.map(e => e.entry_id);
    for (const { entryId } of queue.value) {
        if (storedSuggestions.has(entryId)) autoplayEntryIds.add(entryId);
    }
    persistAutoplayEntryIds();
    history.value = historyRows.map(mapQueueEntry);

    if (!snap.current) return;

    // Lazy N×1 validation: only a library current track is resolved on restore;
    // pending entries are validated just before playing.
    const transition = beginTransition();
    isLoadingSource.value = true;
    try {
        const restoredEntry = mapQueueEntry(snap.current);
        const provider = isProviderEntry(restoredEntry);
        if (!provider) {
            const meta = await getTrackMetadata(restoredEntry.trackId);
            if (transition.aborted) return;
            restoredEntry.track = projectMetadata(meta);
        }
        const result = provider
            ? await playerLoadQueueEntry(restoredEntry.entryId, false, effectiveEngineVolume())
            : await playerLoadTrack(restoredEntry.trackId, false, effectiveEngineVolume());
        if (transition.aborted) return;
        engineSeq = result.seq;
        loadedPath = provider
            ? (result.stream ? `provider-stream:${restoredEntry.entryId}` : `provider:${restoredEntry.entryId}`)
            : (result.stream ? `stream:${restoredEntry.trackId}` : `track:${restoredEntry.trackId}`);
        streamQuality.value = result.stream
            ? {
                serviceName: result.stream.serviceName,
                qualityLabel: result.stream.qualityLabel,
                qualityTier: result.stream.qualityTier,
                matchMethod: result.stream.matchMethod,
            }
            : null;
        streamError.value = null;
        isBuffering.value = false;
        engineState = 'paused';
        const savedPos = Number.isFinite(snap.position_sec) && snap.position_sec >= 0 ? snap.position_sec : 0;
        const maxPos = result.durationSec !== null && result.durationSec > 0 ? result.durationSec : savedPos;
        const pos = Math.min(savedPos, maxPos);
        if (pos > 0) {
            await playerSeek(pos);
            if (transition.aborted) return;
        }
        positionSec.value = pos;
        durationSec.value = result.durationSec ?? 0;
        // Se conserva la identidad persistida de la pista actual.
        currentEntry.value = restoredEntry;
    } catch {
        if (transition.aborted) return;
        // Track gone or without a local file: start with no current; the
        // restored queue is kept for the first play().
        currentEntry.value = null;
    } finally {
        if (!transition.aborted) isLoadingSource.value = false;
    }
}

// Position persistence when the window is hidden (not on every timeupdate).
if (typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', () => {
        if (document.visibilityState === 'hidden') {
            const pos = positionSec.value;
            persistQueueWrite('position', () => playbackStateSetPosition(pos));
        }
    });
}

export function usePlayer() {
    return {
        // Previous state (surface unchanged)
        current, isPlaying, positionSec, durationSec, playbackRate, error, isLoadingSource,
        isBuffering, streamQuality, streamError,
        playbackStatus, playbackStatusDetail,
        upNext,
        // New state (phase 1)
        queue, history, shuffle, repeat, volume, muted,
        // Previous actions
        play, playNext, toggle, retryCurrent, stop, seek, setRate,
        // Proveedor P10b (#409): entradas efímeras sin materializar biblioteca.
        playProviderItem, enqueueProvider,
        // New actions (phase 1)
        enqueue, enqueueMany, replaceQueueAndPlay, playFrom, clearQueue, removeEntry, moveEntry, playEntryNow,
        next, previous, setVolume, setMuted, toggleShuffle, cycleRepeat,
        autoplay, setAutoplay, startRadio,
        restoreFromPersistence,
        // PL-09 / PL-10: Fullscreen / expanded player
        isFullscreenOpen, openFullscreen, closeFullscreen, toggleFullscreen,
    };
}

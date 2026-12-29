/**
 * Playlists API
 * 
 * Tauri commands for playlist management.
 */

import { invokeCommand } from './tauri';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';
import { displayPlaylistName } from '@/utils/playlistCatalog';
import { asArray, asNumber, asRecord, asString } from './normalize';
import type {
    Playlist,
    PlaylistTrack,
    PlaylistTrackOccurrence,
    ImportResult,
    PlaylistConflictMode,
    PlaylistConflictReview,
    PlaylistConflictReviewStatus,
    PlaylistConflictState,
    PlaylistConflictResolution,
    PlaylistConflictTrack,
    PlaylistDuplicateCandidate,
    PlaylistDuplicateDecision,
    PlaylistDuplicateDiffTrack,
    PlaylistPushMode,
    PlaylistPushSourceState,
    PlaylistPushState,
    PlaylistPushStatus,
    PlaylistSendAccount,
    PlaylistSendPreview,
    PlaylistSendResult,
    SmartPlaylistPreview,
    SmartPlaylistPreviewTrack,
} from './types';

/**
 * Normalize an ImportResult so counts default to 0 and errors is always an array.
 */
function normalizeImportResult(raw: unknown): ImportResult {
    const rec = asRecord(raw);
    return {
        imported: asNumber(rec?.imported),
        skipped: asNumber(rec?.skipped),
        errors: Array.isArray(rec?.errors) ? (rec.errors as string[]) : [],
    };
}

function normalizePlaylist(playlist: Playlist): Playlist {
    return {
        ...playlist,
        name: displayPlaylistName(playlist.name),
    };
}

function normalizePlaylistList(raw: unknown): Playlist[] {
    return asArray<Playlist>(raw).map(normalizePlaylist);
}

// ==============================================
// PLAYLIST CONFLICT MODES / REVIEWS (#410)
// ==============================================

function normalizeConflictMode(raw: unknown): PlaylistConflictMode {
    const value = asString(raw, 'gana_proveedor');
    return value === 'editable' || value === 'gana_local' ? value : 'gana_proveedor';
}

function normalizeConflictTrackIds(raw: unknown): number[] | null {
    if (!Array.isArray(raw)) return null;
    return raw.filter((id): id is number => typeof id === 'number' && Number.isSafeInteger(id));
}

function normalizeConflictTracks(raw: unknown): PlaylistConflictTrack[] {
    return asArray(raw).map(item => {
        const rec = asRecord(item);
        return {
            track_id: asNumber(rec?.track_id),
            title: typeof rec?.title === 'string' ? rec.title : null,
            artist_name: typeof rec?.artist_name === 'string' ? rec.artist_name : null,
        };
    });
}

function normalizeConflictReview(raw: unknown): PlaylistConflictReview {
    const rec = asRecord(raw);
    return {
        id: asNumber(rec?.id),
        playlist_id: asNumber(rec?.playlist_id),
        playlist_name: displayPlaylistName(typeof rec?.playlist_name === 'string' ? rec.playlist_name : null),
        service_name: typeof rec?.service_name === 'string' ? rec.service_name : null,
        conflict_kind: asString(rec?.conflict_kind) === 'membership' ? 'membership' : 'name',
        local_value: typeof rec?.local_value === 'string' ? rec.local_value : null,
        provider_value: typeof rec?.provider_value === 'string' ? rec.provider_value : null,
        status: normalizeConflictStatus(rec?.status),
        created_at: asString(rec?.created_at),
        updated_at: asString(rec?.updated_at),
        resolved_at: typeof rec?.resolved_at === 'string' ? rec.resolved_at : null,
        local_track_ids: normalizeConflictTrackIds(rec?.local_track_ids),
        provider_track_ids: normalizeConflictTrackIds(rec?.provider_track_ids),
        provider_added: normalizeConflictTracks(rec?.provider_added),
        provider_removed: normalizeConflictTracks(rec?.provider_removed),
    };
}

function normalizeConflictStatus(raw: unknown): PlaylistConflictReviewStatus {
    const value = asString(raw, 'needs_review');
    return value === 'resolved_local' || value === 'resolved_provider' || value === 'dismissed'
        ? value
        : 'needs_review';
}

function normalizeConflictState(raw: unknown, playlistId: number): PlaylistConflictState {
    const rec = asRecord(raw);
    return {
        playlist_id: asNumber(rec?.playlist_id, playlistId),
        conflict_mode: normalizeConflictMode(rec?.conflict_mode),
        service_name: typeof rec?.service_name === 'string' ? rec.service_name : null,
        is_remote: rec?.is_remote === true,
        requires_mode_choice: rec?.requires_mode_choice === true,
        pending_reviews: asArray(rec?.pending_reviews).map(normalizeConflictReview),
    };
}

/** Estado de conflicto de una playlist: modo, si es remota y revisiones pendientes. */
export async function getPlaylistConflictState(playlistId: number): Promise<PlaylistConflictState> {
    const raw = await invokeCommand<unknown>('get_playlist_conflict_state', { playlistId });
    return normalizeConflictState(raw, playlistId);
}

/** Persiste el modo elegido (`editable`, `gana_proveedor` o `gana_local`). */
export async function setPlaylistConflictMode(
    playlistId: number,
    mode: PlaylistConflictMode
): Promise<PlaylistConflictState> {
    const raw = await invokeCommand<unknown>('set_playlist_conflict_mode', { playlistId, mode });
    return normalizeConflictState(raw, playlistId);
}

/** Revisiones de conflicto; sin filtros devuelve solo las pendientes. */
export async function listPlaylistConflictReviews(params: {
    playlistId?: number | null;
    status?: PlaylistConflictReviewStatus | null;
} = {}): Promise<PlaylistConflictReview[]> {
    const raw = await invokeCommand<unknown>('list_playlist_conflict_reviews', {
        playlistId: params.playlistId ?? null,
        status: params.status ?? null,
    });
    return asArray(raw).map(normalizeConflictReview);
}

/**
 * Resuelve una revisión con una acción explícita. Solo `provider` aplica el
 * valor remoto; `local` y `dismiss` conservan lo que ya tiene la playlist.
 */
export async function resolvePlaylistConflictReview(
    reviewId: number,
    resolution: PlaylistConflictResolution,
    seenProviderValue?: string | null
): Promise<PlaylistConflictReview> {
    const raw = await invokeCommand<unknown>('resolve_playlist_conflict_review', {
        reviewId,
        resolution,
        seenProviderValue: seenProviderValue ?? undefined,
    });
    if (resolution === 'provider') invalidateLibraryPages('playlist');
    return normalizeConflictReview(raw);
}

// ==============================================
// PLAYLIST CHANGES NOT SENT (#422, #888)
// ==============================================

const PUSH_STATUSES: readonly PlaylistPushStatus[] = [
    'idle',
    'pending',
    'in_progress',
    'error',
    'synced',
];

function normalizePushMode(raw: unknown): PlaylistPushMode {
    return asString(raw) === 'push' ? 'push' : 'off';
}

function normalizePushStatus(raw: unknown): PlaylistPushStatus {
    const value = asString(raw, 'idle') as PlaylistPushStatus;
    return PUSH_STATUSES.includes(value) ? value : 'idle';
}

function normalizePushSource(raw: unknown): PlaylistPushSourceState {
    const rec = asRecord(raw);
    return {
        account_id: asNumber(rec?.account_id),
        service_name: asString(rec?.service_name),
        account_label: asString(rec?.account_label),
        linked: rec?.linked !== false,
        push_mode: normalizePushMode(rec?.push_mode),
        status: normalizePushStatus(rec?.status),
        last_synced_at: typeof rec?.last_synced_at === 'string' ? rec.last_synced_at : null,
        last_error: typeof rec?.last_error === 'string' ? rec.last_error : null,
        orphaned: rec?.orphaned === true,
    };
}

function normalizePushState(raw: unknown, playlistId: number): PlaylistPushState {
    const rec = asRecord(raw);
    return {
        playlist_id: asNumber(rec?.playlist_id, playlistId),
        playlist_mode: normalizePushMode(rec?.playlist_mode),
        conflict_mode: normalizeConflictMode(rec?.conflict_mode),
        is_remote: rec?.is_remote === true,
        read_only: rec?.read_only === true,
        sources: asArray(rec?.sources).map(normalizePushSource),
    };
}

/**
 * Cuentas con copia de la playlist y si les faltan cambios locales. En
 * `gana_proveedor` llega `read_only: true` y la ficha no ofrece control.
 */
export async function getPlaylistPushState(playlistId: number): Promise<PlaylistPushState> {
    const raw = await invokeCommand<unknown>('get_playlist_push_state', { playlistId });
    return normalizePushState(raw, playlistId);
}

/** Activa o apaga el aviso de cambios sin enviar de la playlist. */
export async function setPlaylistPushMode(
    playlistId: number,
    mode: PlaylistPushMode
): Promise<PlaylistPushState> {
    const raw = await invokeCommand<unknown>('set_playlist_push_mode', { playlistId, mode });
    return normalizePushState(raw, playlistId);
}

/** Activa o apaga el aviso para una cuenta concreta. */
export async function setPlaylistSourcePushMode(
    playlistId: number,
    accountId: number,
    mode: PlaylistPushMode
): Promise<PlaylistPushState> {
    const raw = await invokeCommand<unknown>('set_playlist_source_push_mode', {
        playlistId,
        accountId,
        mode,
    });
    return normalizePushState(raw, playlistId);
}

// ==============================================
// SEND A PLAYLIST TO AN ACCOUNT (#888)
// ==============================================

function optionalString(raw: unknown): string | null {
    return typeof raw === 'string' && raw ? raw : null;
}

/** Cuentas de Qobuz, Spotify y Tidal a las que se puede enviar la playlist. */
export async function listPlaylistSendAccounts(playlistId: number): Promise<PlaylistSendAccount[]> {
    const raw = await invokeCommand<unknown>('list_playlist_send_accounts', { playlistId });
    return asArray(raw).map(item => {
        const rec = asRecord(item);
        return {
            account_id: asNumber(rec?.account_id),
            service_name: asString(rec?.service_name),
            account_label: asString(rec?.account_label),
            blocked_reason: optionalString(rec?.blocked_reason),
            status: normalizePushStatus(rec?.status),
            last_sent_at: optionalString(rec?.last_sent_at),
            last_error: optionalString(rec?.last_error),
        };
    });
}

/**
 * Prepara el envío: lee la cuenta y busca las pistas en su catálogo, sin
 * escribir nada. Avisa del avance con `playlist-send-progress`.
 */
export async function previewPlaylistSend(
    playlistId: number,
    accountId: number
): Promise<PlaylistSendPreview> {
    return invokeCommand<PlaylistSendPreview>('preview_playlist_send', { playlistId, accountId });
}

/** Detiene la búsqueda en curso y descarta la vista previa. */
export async function cancelPlaylistSendPreview(): Promise<void> {
    await invokeCommand<void>('cancel_playlist_send_preview');
}

/** Escribe en la cuenta lo que enseñó la vista previa. Cada una sirve una vez. */
export async function confirmPlaylistSend(previewId: string): Promise<PlaylistSendResult> {
    return invokeCommand<PlaylistSendResult>('confirm_playlist_send', { previewId });
}

// ==============================================
// PLAYLIST NEAR-DUPLICATES (#75)
// ==============================================

function normalizeDuplicateDiffTrack(raw: unknown): PlaylistDuplicateDiffTrack {
    const rec = asRecord(raw);
    return {
        track_id: asNumber(rec?.track_id),
        title: asString(rec?.title),
        artist_name: typeof rec?.artist_name === 'string' ? rec.artist_name : null,
    };
}

function normalizeDuplicateCandidate(raw: unknown): PlaylistDuplicateCandidate {
    const rec = asRecord(raw);
    return {
        review_id: asNumber(rec?.review_id),
        playlist_id: asNumber(rec?.playlist_id),
        other_playlist_id: asNumber(rec?.other_playlist_id),
        other_playlist_name: displayPlaylistName(
            typeof rec?.other_playlist_name === 'string' ? rec.other_playlist_name : null,
        ),
        other_service_name: typeof rec?.other_service_name === 'string' ? rec.other_service_name : null,
        other_account_name: typeof rec?.other_account_name === 'string' ? rec.other_account_name : null,
        status: asString(rec?.status) === 'merged' ? 'merged' : 'possible_duplicate',
        shared_tracks: asNumber(rec?.shared_tracks),
        union_tracks: asNumber(rec?.union_tracks),
        similarity_permille: asNumber(rec?.similarity_permille),
        only_in_playlist: asArray(rec?.only_in_playlist).map(normalizeDuplicateDiffTrack),
        only_in_other: asArray(rec?.only_in_other).map(normalizeDuplicateDiffTrack),
        detected_at: asString(rec?.detected_at),
        decided_at: typeof rec?.decided_at === 'string' ? rec.decided_at : null,
    };
}

/** Casi duplicados de una playlist (pendientes y fusionados) con su diff. */
export async function getPlaylistDuplicates(playlistId: number): Promise<PlaylistDuplicateCandidate[]> {
    const raw = await invokeCommand<unknown>('get_playlist_duplicates', { playlistId });
    return asArray(raw).map(normalizeDuplicateCandidate);
}

/** Par de casi duplicados sin decidir, para la bandeja de revisiones. */
export interface PendingPlaylistDuplicate {
    review_id: number;
    playlist_id: number;
    playlist_name: string;
    other_playlist_name: string;
    shared_tracks: number;
    union_tracks: number;
}

export async function getPendingPlaylistDuplicates(): Promise<PendingPlaylistDuplicate[]> {
    const raw = await invokeCommand<unknown>('get_pending_playlist_duplicates');
    return asArray(raw).map((value) => {
        const rec = asRecord(value);
        return {
            review_id: asNumber(rec?.review_id),
            playlist_id: asNumber(rec?.playlist_id),
            playlist_name: displayPlaylistName(
                typeof rec?.playlist_name === 'string' ? rec.playlist_name : null,
            ),
            other_playlist_name: displayPlaylistName(
                typeof rec?.other_playlist_name === 'string' ? rec.other_playlist_name : null,
            ),
            shared_tracks: asNumber(rec?.shared_tracks),
            union_tracks: asNumber(rec?.union_tracks),
        };
    });
}

/**
 * Decide un par: `merge` agrupa ambas playlists en una canónica sin borrar
 * filas; `dismiss` lo descarta o separa un par ya fusionado.
 */
export async function resolvePlaylistDuplicate(
    playlistId: number,
    otherPlaylistId: number,
    decision: PlaylistDuplicateDecision
): Promise<PlaylistDuplicateCandidate[]> {
    const raw = await invokeCommand<unknown>('resolve_playlist_duplicate', {
        playlistId,
        otherPlaylistId,
        decision,
    });
    return asArray(raw).map(normalizeDuplicateCandidate);
}

// ==============================================
// PLAYLIST QUERIES
// ==============================================

/**
 * Get all playlists for the current user
 */
export async function getPlaylists(): Promise<Playlist[]> {
    return normalizePlaylistList(await invokeCommand<unknown>('get_playlists'));
}

/**
 * Get a single playlist by ID
 */
export async function getPlaylist(id: number): Promise<Playlist> {
    const raw = await invokeCommand<Playlist>('get_playlist', { id });
    return raw ? normalizePlaylist(raw) : raw;
}

/**
 * Get tracks in a playlist
 */
export async function getPlaylistTracks(
    playlistId: number,
    offset?: number,
    limit?: number,
    sortBy?: PlaylistTrackSortBy | null,
    direction?: PlaylistTrackSortDirection | null
): Promise<PlaylistTrack[]> {
    const args: Record<string, unknown> = {
        playlistId,
        offset,
        limit,
    };
    if (sortBy) args.sortBy = sortBy;
    if (direction) args.direction = direction;
    const raw = await invokeCommand<unknown>('get_playlist_tracks', args);
    // Support direct array or paginated LibraryPage response
    if (Array.isArray(raw)) {
        return raw as PlaylistTrack[];
    }
    if (raw && typeof raw === 'object' && 'tracks' in raw && Array.isArray((raw as { tracks: unknown }).tracks)) {
        const page = raw as { tracks: Array<Record<string, unknown>> };
        return page.tracks.map((t, idx) => ({
            id: asNumber(t.id),
            track_id: asNumber(t.track_id, asNumber(t.id)),
            position: asNumber(t.position, asNumber(t.track_number, idx)),
            title: asString(t.title),
            artist_name: asString(t.artist_name, 'Unknown Artist'),
            album_name: typeof t.album_name === 'string' ? t.album_name : null,
        }));
    }
    return [];
}

/**
 * Search playlists by name
 */
export async function searchPlaylists(query: string): Promise<Playlist[]> {
    const playlists = await getPlaylists();
    const q = (query || '').trim().toLowerCase();
    if (!q) return playlists;
    return playlists.filter(p => {
        const nameMatch = typeof p?.name === 'string' && p.name.toLowerCase().includes(q);
        const descMatch = typeof p?.description === 'string' && p.description.toLowerCase().includes(q);
        return nameMatch || descMatch;
    });
}

// ==============================================
// PLAYLIST MUTATIONS
// ==============================================

/**
 * Create a new playlist
 */
export async function createPlaylist(params: {
    name: string;
    description?: string;
    is_public?: boolean;
    accountId?: number;
}): Promise<Playlist> {
    const raw = await invokeCommand<unknown>('create_playlist', {
        // P-01: las smart playlists son locales; no se manda cuenta.
        accountId: params.accountId ?? null,
        name: params.name,
        description: params.description ?? null,
        isPublic: params.is_public ?? null,
    });
    invalidateLibraryPages('playlist');

    let id: number | null = null;
    if (typeof raw === 'number') {
        id = raw;
    } else if (raw && typeof raw === 'object') {
        const rec = raw as Record<string, unknown>;
        if (typeof rec.id === 'number') {
            id = rec.id;
        } else if (typeof rec.id === 'string') {
            const parsed = parseInt(rec.id, 10);
            if (!isNaN(parsed)) id = parsed;
        }
    }

    if (id !== null) {
        try {
            const playlist = await getPlaylist(id);
            if (playlist) {
                return playlist;
            }
        } catch {
            // fallback below
        }
    }

    const rec = asRecord(raw);
    return {
        id: id ?? asNumber(rec?.id, 0),
        name: asString(rec?.name, params.name),
        description: rec?.description !== undefined ? (rec.description as string | null) : (params.description ?? null),
        owner_name: rec?.owner_name !== undefined ? (rec.owner_name as string | null) : null,
        track_count: asNumber(rec?.track_count, 0),
        image_url: rec?.image_url !== undefined ? (rec.image_url as string | null) : null,
        service_name: asString(rec?.service_name, 'local'),
    } as unknown as Playlist;
}

/**
 * Update a playlist
 */
export async function updatePlaylist(params: {
    id: number;
    name?: string;
    description?: string;
    is_public?: boolean;
}): Promise<Playlist> {
    const playlist = await invokeCommand<Playlist>('update_playlist', params);
    invalidateLibraryPages('playlist');
    return playlist;
}

/**
 * Delete a playlist
 */
export async function deletePlaylist(id: number): Promise<void> {
    await invokeCommand<void>('delete_playlist', { id });
    invalidateLibraryPages('playlist');
}

/**
 * Add tracks to a playlist
 */
export async function addTracksToPlaylist(playlistId: number, trackIds: number[]): Promise<number> {
    await invokeCommand<unknown>('add_to_playlist', {
        playlistId,
        trackIds,
    });
    invalidateLibraryPages('playlist');
    return trackIds.length;
}

/**
 * Remove occurrences from a playlist
 *
 * PL02 (#367): cada entrada identifica la ocurrencia por su `position`; el
 * backend borra esa fila concreta, no la de menor posición de la pista.
 */
export async function removeTracksFromPlaylist(playlistId: number, occurrences: PlaylistTrackOccurrence[]): Promise<number> {
    const res = await invokeCommand<unknown>('remove_from_playlist', {
        playlistId,
        occurrences,
    });
    invalidateLibraryPages('playlist');
    return typeof res === 'number' ? res : occurrences.length;
}

/**
 * Reorder tracks in a playlist
 */
export async function reorderPlaylistTracks(playlistId: number, positions: { trackId: number; newPosition: number }[]): Promise<void> {
    await invokeCommand<void>('reorder_playlist_tracks', {
        playlistId,
        positions
    });
    invalidateLibraryPages('playlist');
}

/**
 * Move a single track occurrence from `fromPosition` to `toPosition` on the backend
 * without loading remaining playlist pages.
 */
export async function movePlaylistTrack(
    playlistId: number,
    fromPosition: number,
    toPosition: number,
): Promise<void> {
    await invokeCommand<void>('move_playlist_track', {
        playlistId,
        fromPosition,
        toPosition,
    });
    invalidateLibraryPages('playlist');
}

// ==============================================
// PLAYLIST SYNC
// ==============================================

/**
 * Import playlists from a service
 */
export async function importPlaylists(service: string): Promise<ImportResult> {
    const s = service.toLowerCase();
    let raw: unknown;
    if (s === 'spotify') {
        raw = await invokeCommand<unknown>('import_spotify_playlists');
    } else if (s === 'qobuz') {
        raw = await invokeCommand<unknown>('import_qobuz_playlists');
    } else if (s === 'tidal') {
        raw = await invokeCommand<unknown>('import_tidal_library');
    } else if (s === 'deezer') {
        raw = await invokeCommand<unknown>('import_deezer_library');
    } else {
        throw new Error(`Unsupported playlist service: ${service}`);
    }
    invalidateLibraryPages('playlist');
    return normalizeImportResult(raw);
}

export interface TidalMixImport {
    playlist_id: number;
    name: string;
    track_count: number;
    /** El mix ya estaba importado: se puso al día su playlist. */
    already_imported: boolean;
    changed: boolean;
    problems: string[];
}

/** ¿Es la URL de un mix de Tidal (`tidal.com/mix/…` o `tidal.com/browse/mix/…`)? */
export function isTidalMixUrl(rawUrl: string): boolean {
    return /^(https?:\/\/)?([\w-]+\.)*tidal\.com\/(browse\/)?mix\/[^/?#]+/i.test(rawUrl.trim());
}

/** Importa como playlist un mix de Tidal; el mismo mix no crea otra copia. */
export async function importTidalMix(url: string): Promise<TidalMixImport> {
    const result = await invokeCommand<TidalMixImport>('import_tidal_mix', { url });
    invalidateLibraryPages('playlist');
    return result;
}

export interface PlaylistUrlImport {
    playlist_id: number;
    name: string;
    service: string;
    account_id: number;
    account_name: string;
    track_count: number;
    already_imported: boolean;
    changed: boolean;
    problems: string[];
}

/** P-05: importa solo la playlist de la URL. Sin `accountId`, prueba las cuentas del servicio. */
export async function importPlaylistUrl(url: string, accountId?: number | null): Promise<PlaylistUrlImport> {
    const result = await invokeCommand<PlaylistUrlImport>('import_playlist_url', {
        url,
        accountId: accountId ?? null,
    });
    invalidateLibraryPages('playlist');
    return result;
}

/**
 * Export playlist to a service
 */
export async function exportPlaylist(playlistId: number, service: string): Promise<{ success: boolean; error?: string }> {
    const raw = await invokeCommand<unknown>('export_playlist', {
        playlistId,
        service
    });
    const rec = asRecord(raw);
    return {
        success: rec?.success === true,
        error: typeof rec?.error === 'string' ? rec.error : undefined,
    };
}

export interface PlaylistServiceSummary {
    service: string;
    playlists: number;
    tracks_linked: number;
    last_synced?: string | null;
}

export interface SyncPlaylistsResult {
    playlists_synced: number;
    tracks_linked: number;
    message: string;
    /** S189-F2-5: per-service breakdown of the local linked catalog. */
    services?: PlaylistServiceSummary[];
}

/**
 * Sync playlists across connected services into SQLite
 */
export async function syncPlaylists(service?: string): Promise<SyncPlaylistsResult> {
    const raw = await invokeCommand<unknown>('sync_playlists', { service });
    invalidateLibraryPages('playlist');
    const rec = asRecord(raw);
    const servicesRaw = Array.isArray(rec?.services) ? rec?.services : [];
    const services: PlaylistServiceSummary[] = servicesRaw.map(s => {
        const item = asRecord(s);
        return {
            service: asString(item?.service),
            playlists: asNumber(item?.playlists),
            tracks_linked: asNumber(item?.tracks_linked),
            last_synced: item?.last_synced ? asString(item?.last_synced) : undefined,
        };
    });
    return {
        playlists_synced: asNumber(rec?.playlists_synced),
        tracks_linked: asNumber(rec?.tracks_linked),
        message: asString(rec?.message),
        services,
    };
}

// ==============================================
// S201 - M3U EXPORT "ONLY THE ONES I ALREADY HAVE" (Mode A)
// ==============================================

/** Track that could not be verified on disk (missing list). */
export interface MissingPlaylistFile {
    track_id: number;
    title: string;
    artist_name?: string | null;
    /** 'sin_archivo_local' | 'archivo_no_encontrado' */
    reason: string;
}

/** Contract of the export_playlist_m3u command (real counts, no invention). */
export interface PlaylistM3uExportResult {
    playlist_id: number;
    playlist_name: string;
    total_tracks: number;
    verified_count: number;
    missing_count: number;
    missing_tracks: MissingPlaylistFile[];
    file_path?: string | null;
    bytes_written?: number | null;
    m3u_content: string;
}

/**
 * S201 Mode A "Only the ones I already have": verifies the playlist tracks'
 * local files with a real stat() and exports an .m3u with ONLY the
 * verified ones. With filePath it writes the file in the backend; without filePath
 * it returns only content and counts (dry-run).
 */
export async function exportPlaylistM3u(
    playlistId: number,
    filePath?: string | null,
    grantToken?: string | null,
): Promise<PlaylistM3uExportResult> {
    const raw = await invokeCommand<unknown>('export_playlist_m3u', {
        playlistId,
        filePath: filePath ?? null,
        grantToken: grantToken ?? null,
    });
    const rec = asRecord(raw);
    return {
        playlist_id: asNumber(rec?.playlist_id, playlistId),
        playlist_name: asString(rec?.playlist_name),
        total_tracks: asNumber(rec?.total_tracks),
        verified_count: asNumber(rec?.verified_count),
        missing_count: asNumber(rec?.missing_count),
        missing_tracks: asArray<MissingPlaylistFile>(rec?.missing_tracks),
        file_path: typeof rec?.file_path === 'string' ? rec.file_path : null,
        bytes_written: typeof rec?.bytes_written === 'number' ? rec.bytes_written : null,
        m3u_content: asString(rec?.m3u_content),
    };
}

export interface PlaylistFileExportResult {
    playlist_id: number;
    playlist_name: string;
    format: string;
    track_count: number;
    file_path: string;
    bytes_written: number;
}

/**
 * Exports any playlist to a portable `.csv`, `.json`, or `.txt` file without
 * requiring locally downloaded audio files on disk.
 */
export async function exportPlaylistFile(
    playlistId: number,
    filePath: string,
    grantToken?: string | null,
): Promise<PlaylistFileExportResult> {
    const raw = await invokeCommand<unknown>('export_playlist_file', {
        playlistId,
        filePath,
        grantToken: grantToken ?? null,
    });
    const rec = asRecord(raw);
    return {
        playlist_id: asNumber(rec?.playlist_id, playlistId),
        playlist_name: asString(rec?.playlist_name),
        format: asString(rec?.format),
        track_count: asNumber(rec?.track_count),
        file_path: asString(rec?.file_path, filePath),
        bytes_written: asNumber(rec?.bytes_written),
    };
}

/**
 * #874: rewrite the library `Playlists/<name>.m3u8` for a local playlist when
 * no download job will close to write it (every track was already downloaded).
 * Reuses the same backend writer as the job close; `null` means there was no
 * track on disk to list, so no file was written.
 */
export async function writePlaylistM3u8(playlistId: number): Promise<string | null> {
    const raw = await invokeCommand<unknown>('write_playlist_m3u8', { playlistId });
    return typeof raw === 'string' ? raw : null;
}

/**
 * Calculate dynamic count of tracks matching smart playlist rules
 */
export async function previewSmartPlaylistCount(rulesJson: string): Promise<number> {
    const raw = await invokeCommand<unknown>('preview_smart_playlist_count', {
        rulesJson,
    });
    return asNumber(raw, 0);
}

function optionalPreviewString(value: unknown): string | null {
    return typeof value === 'string' ? value : null;
}

function optionalPreviewNumber(value: unknown): number | null {
    return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function normalizeSmartPreviewTrack(raw: unknown): SmartPlaylistPreviewTrack {
    const rec = asRecord(raw);
    return {
        id: asNumber(rec?.id),
        title: asString(rec?.title),
        artistName: optionalPreviewString(rec?.artistName ?? rec?.artist_name),
        albumName: optionalPreviewString(rec?.albumName ?? rec?.album_name),
        durationMs: optionalPreviewNumber(rec?.durationMs ?? rec?.duration_ms),
        genre: optionalPreviewString(rec?.genre),
        releaseYear: optionalPreviewNumber(rec?.releaseYear ?? rec?.release_year),
        playCount: asNumber(rec?.playCount ?? rec?.play_count),
        lastPlayed: optionalPreviewString(rec?.lastPlayed ?? rec?.last_played),
        isFavorite: (rec?.isFavorite ?? rec?.is_favorite) === true,
        downloaded: rec?.downloaded === true,
    };
}

/**
 * Preview v2: recuento y primera página del resultado de las reglas, sin
 * persistir nada. El mismo JSON que se manda aquí es el que se guarda, así que
 * el preview y la playlist materializada comparten WHERE/ORDER BY.
 */
export async function previewSmartPlaylist(
    rulesJson: string,
    offset: number = 0,
    limit?: number | null
): Promise<SmartPlaylistPreview> {
    const safeOffset = Number.isSafeInteger(offset) ? Math.max(0, offset) : 0;
    const raw = await invokeCommand<unknown>('preview_smart_playlist', {
        rulesJson,
        offset: safeOffset,
        limit: limit ?? null,
    });
    const rec = asRecord(raw);
    return {
        count: asNumber(rec?.count),
        offset: asNumber(rec?.offset, safeOffset),
        limit: asNumber(rec?.limit),
        tracks: asArray(rec?.tracks).map(normalizeSmartPreviewTrack),
    };
}

/**
 * Edita las reglas (y opcionalmente el nombre) de una smart playlist. El
 * backend re-materializa `playlist_tracks` y devuelve la playlist actualizada.
 */
export async function updateSmartPlaylist(params: {
    playlistId: number;
    name?: string;
    rulesJson: string;
}): Promise<Playlist> {
    const playlist = await invokeCommand<Playlist>('update_smart_playlist', {
        playlistId: params.playlistId,
        name: params.name ?? null,
        rulesJson: params.rulesJson,
    });
    invalidateLibraryPages('playlist');
    return playlist;
}

/**
 * Create a smart playlist, evaluate its rules against library tracks, and persist it
 */
export async function createSmartPlaylist(params: {
    name: string;
    rulesJson: string;
    accountId?: number;
}): Promise<Playlist> {
    const playlist = await invokeCommand<Playlist>('create_smart_playlist', {
        name: params.name,
        rulesJson: params.rulesJson,
        accountId: params.accountId ?? 1,
    });
    invalidateLibraryPages('playlist');
    return playlist;
}

// ==============================================
// REMOTE PLAYLIST BRIDGE (IN-5: exposed backend capabilities)
// ==============================================

/** Generic bridge envelope returned by playlist_bridge.py commands. */
export interface PlaylistBridgeResult {
    success: boolean;
    data?: Record<string, unknown> | null;
    error?: string | null;
}

/**
 * Fetch the tracks of a remote service playlist (playlist_bridge.py `get`).
 * Exposes `fetch_remote_playlist_tracks`, the only way to inspect a remote
 * playlist's contents before importing it.
 */
export async function fetchRemotePlaylistTracks(
    service: string,
    playlistId: string
): Promise<PlaylistBridgeResult> {
    const raw = await invokeCommand<unknown>('fetch_remote_playlist_tracks', { service, playlistId });
    const rec = asRecord(raw);
    return {
        success: rec?.success === true,
        data: asRecord(rec?.data ?? null),
        error: typeof rec?.error === 'string' ? rec.error : undefined,
    };
}

/**
 * Classify the entries of a playlist file by ISRC availability for a transfer to
 * `targetService` (playlist_bridge.py `match`).
 *
 * The target service catalog is NOT queried: the bridge reports which entries carry
 * an ISRC. Real ISRC matching happens against the local library in Rust
 * (commands::playlists::match_entry_to_track).
 */
export async function matchPlaylistToService(
    playlistFile: string,
    targetService: string
): Promise<PlaylistBridgeResult> {
    const raw = await invokeCommand<unknown>('match_playlist_to_service', {
        playlistFile,
        targetService
    });
    const rec = asRecord(raw);
    return {
        success: rec?.success === true,
        data: asRecord(rec?.data ?? null),
        error: typeof rec?.error === 'string' ? rec.error : undefined,
    };
}

/** TASK-107 sanitization statistics (camelCase, matches Rust PlaylistSanitizationStats). */
export interface PlaylistSanitizationStats {
    duplicate_tracks_purged: number;
    playlists_recompacted: number;
    track_counts_updated: number;
    playlist_names_disambiguated: number;
}

/**
 * Sanitize all playlists in the library (purge intra-playlist duplicates,
 * recompact positions, sync track counts, disambiguate names).
 */
export async function sanitizePlaylists(): Promise<PlaylistSanitizationStats> {
    const raw = await invokeCommand<unknown>('sanitize_playlists');
    invalidateLibraryPages('playlist');
    const rec = asRecord(raw);
    return {
        duplicate_tracks_purged: asNumber(rec?.duplicate_tracks_purged),
        playlists_recompacted: asNumber(rec?.playlists_recompacted),
        track_counts_updated: asNumber(rec?.track_counts_updated),
        playlist_names_disambiguated: asNumber(rec?.playlist_names_disambiguated),
    };
}

// ==============================================
// FE-6: PLAYLIST IMPORT FROM FILE
// ==============================================

/** Track from the file that could not be linked (camelCase, matches Rust UnmatchedImportedEntry). */
export interface UnmatchedImportedEntry {
    title: string;
    artist: string | null;
}

/** Result of the import from a file (camelCase, matches Rust ImportPlaylistFromFileResult). */
export interface ImportPlaylistFromFileResult {
    playlistId: number;
    playlistName: string;
    /** Total entries parsed from the file. */
    totalEntries: number;
    /** Entries linked to existing tracks. */
    matchedCount: number;
    unmatched: UnmatchedImportedEntry[];
}

/**
 * FE-6: import a playlist from a file's content (.m3u/.m3u8/.csv/.txt).
 *
 * The frontend reads the file via the File API (no backend filesystem scope
 * needed) and sends name + content; the backend parses it, matches each entry
 * against the local library (ISRC, local file path, title+artist, title),
 * creates the playlist and reports unmatched entries honestly.
 */
export async function importPlaylistFromFile(params: {
    fileName: string;
    content: string;
    name?: string;
    accountId?: number;
}): Promise<ImportPlaylistFromFileResult> {
    const raw = await invokeCommand<unknown>('import_playlist_from_file', {
        fileName: params.fileName,
        content: params.content,
        name: params.name ?? null,
        accountId: params.accountId ?? null,
    });
    invalidateLibraryPages('playlist');
    const rec = asRecord(raw);
    return {
        playlistId: asNumber(rec?.playlistId),
        playlistName: asString(rec?.playlistName),
        totalEntries: asNumber(rec?.totalEntries),
        matchedCount: asNumber(rec?.matchedCount),
        unmatched: asArray<UnmatchedImportedEntry>(rec?.unmatched),
    };
}

/** Resultado del refresco en una de las cuentas que aportan la playlist. */
export interface PlaylistSourceRefresh {
    account_id: number;
    service: string;
    /** completed | partial | failed | unsupported */
    status: string;
    message: string;
    playlists_refreshed: number;
    tracks_imported: number;
    errors: string[];
}

export interface PlaylistRefreshResult {
    playlist_id: number;
    scope: string;
    sources: PlaylistSourceRefresh[];
}

/**
 * #78 (ADR-0006, decisión 25): refresca una playlist remota desde su ficha
 * sin barrer la cuenta. Cada cuenta que la aporta corre su propio refresco;
 * las del mismo servicio se encolan y las de otro servicio corren en paralelo.
 */
export async function refreshPlaylist(playlistId: number): Promise<PlaylistRefreshResult> {
    const result = await invokeCommand<PlaylistRefreshResult>('refresh_playlist', { playlistId });
    invalidateLibraryPages('playlist');
    return result;
}

// ==============================================
// PLAYLIST TOOLS: CLONE, MERGE, SPLIT, SORT
// ==============================================

export interface ClonePlaylistResult {
    playlistId: number;
    name: string;
    trackCount: number;
}

export type MergePlaylistsMode = 'append' | 'join';

export interface MergePlaylistsParams {
    mode: MergePlaylistsMode;
    sourcePlaylistIds: number[];
    targetPlaylistId?: number | null;
    newName?: string | null;
    deduplicate?: boolean;
}

export interface MergePlaylistsResult {
    playlistId: number;
    name: string;
    trackCount: number;
    addedCount: number;
    duplicatesSkipped: number;
}

export type SplitPlaylistMode = 'by_track_count' | 'by_part_count';

export interface SplitPlaylistParams {
    playlistId: number;
    mode: SplitPlaylistMode;
    value: number;
    namePrefix?: string | null;
}

export interface SplitPlaylistPart {
    playlistId: number;
    name: string;
    trackCount: number;
}

export interface SplitPlaylistResult {
    parts: SplitPlaylistPart[];
}

export type PlaylistTrackSortBy = 'title' | 'artist' | 'album' | 'added_at' | 'duration' | 'shuffle';
export type PlaylistTrackSortDirection = 'asc' | 'desc';

export interface SortPlaylistTracksResult {
    playlistId: number;
    trackCount: number;
    previousOrder: Array<{ trackId: number; newPosition: number }>;
}

export async function clonePlaylist(
    playlistId: number,
    newName?: string,
): Promise<ClonePlaylistResult> {
    const raw = await invokeCommand<unknown>('clone_playlist', {
        playlistId,
        newName: newName ?? null,
    });
    invalidateLibraryPages('playlist');
    const rec = asRecord(raw);
    return {
        playlistId: asNumber(rec?.playlistId),
        name: asString(rec?.name),
        trackCount: asNumber(rec?.trackCount),
    };
}

export async function mergePlaylists(
    params: MergePlaylistsParams,
): Promise<MergePlaylistsResult> {
    const raw = await invokeCommand<unknown>('merge_playlists', {
        mode: params.mode,
        sourcePlaylistIds: params.sourcePlaylistIds,
        targetPlaylistId: params.targetPlaylistId ?? null,
        newName: params.newName ?? null,
        deduplicate: params.deduplicate ?? false,
    });
    invalidateLibraryPages('playlist');
    const rec = asRecord(raw);
    return {
        playlistId: asNumber(rec?.playlistId),
        name: asString(rec?.name),
        trackCount: asNumber(rec?.trackCount),
        addedCount: asNumber(rec?.addedCount),
        duplicatesSkipped: asNumber(rec?.duplicatesSkipped),
    };
}

export async function splitPlaylist(
    params: SplitPlaylistParams,
): Promise<SplitPlaylistResult> {
    const raw = await invokeCommand<unknown>('split_playlist', {
        playlistId: params.playlistId,
        mode: params.mode,
        value: params.value,
        namePrefix: params.namePrefix ?? null,
    });
    invalidateLibraryPages('playlist');
    const rec = asRecord(raw);
    const partsRaw = asArray<unknown>(rec?.parts);
    return {
        parts: partsRaw.map((entry) => {
            const p = asRecord(entry);
            return {
                playlistId: asNumber(p?.playlistId),
                name: asString(p?.name),
                trackCount: asNumber(p?.trackCount),
            };
        }),
    };
}

export async function sortPlaylistTracks(
    playlistId: number,
    sortBy: PlaylistTrackSortBy,
    direction: PlaylistTrackSortDirection = 'asc',
): Promise<SortPlaylistTracksResult> {
    const raw = await invokeCommand<unknown>('sort_playlist_tracks', {
        playlistId,
        sortBy,
        direction,
    });
    invalidateLibraryPages('playlist');
    const rec = asRecord(raw);
    const previousOrder = asArray<unknown>(rec?.previousOrder)
        .map((entry) => {
            const item = asRecord(entry);
            return {
                trackId: asNumber(item?.trackId, asNumber(item?.track_id)),
                newPosition: asNumber(item?.newPosition, asNumber(item?.new_position)),
            };
        })
        .filter((item) => item.trackId > 0);
    return {
        playlistId: asNumber(rec?.playlistId, playlistId),
        trackCount: asNumber(rec?.trackCount),
        previousOrder,
    };
}

// Export as namespace
export const playlistsApi = {
    refreshPlaylist,
    getPlaylists,
    getPlaylist,
    getPlaylistTracks,
    searchPlaylists,
    createPlaylist,
    updatePlaylist,
    deletePlaylist,
    addTracksToPlaylist,
    removeTracksFromPlaylist,
    reorderPlaylistTracks,
    movePlaylistTrack,
    clonePlaylist,
    mergePlaylists,
    splitPlaylist,
    sortPlaylistTracks,
    importPlaylists,
    importTidalMix,
    exportPlaylist,
    exportPlaylistM3u,
    exportPlaylistFile,
    writePlaylistM3u8,
    syncPlaylists,
    previewSmartPlaylistCount,
    previewSmartPlaylist,
    createSmartPlaylist,
    updateSmartPlaylist,
    fetchRemotePlaylistTracks,
    matchPlaylistToService,
    sanitizePlaylists,
    importPlaylistFromFile,
    getPlaylistConflictState,
    setPlaylistConflictMode,
    listPlaylistConflictReviews,
    resolvePlaylistConflictReview,
    getPlaylistPushState,
    setPlaylistPushMode,
    setPlaylistSourcePushMode,
    listPlaylistSendAccounts,
    previewPlaylistSend,
    cancelPlaylistSendPreview,
    confirmPlaylistSend,
    getPlaylistDuplicates,
    getPendingPlaylistDuplicates,
    resolvePlaylistDuplicate,
};


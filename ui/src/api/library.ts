/**
 * Library API
 * 
 * Tauri commands for library management and local scanning.
 */

import { invokeCommand } from './tauri';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';
import { recordFavorite } from '@/composables/favoriteState';
import { formatActionError } from '@/composables/useActionError';
import { enqueueDownloads } from './downloadEnqueue';
import { displayPlaylistName } from '@/utils/playlistCatalog';
import { asArray, asNumber, asString, asRecord, pick, pickArray, pickNumber, optionalNumber, optionalString } from './normalize';
import type { LibraryTrack, LibraryPage, LibraryStats, Playlist, SearchResult, AlbumDetail, ArtistDetail, TopArtist, TopGenre, QualityBucket, TrackSourceAvailability, QueueTrack } from './types';
import type {
    LibraryQuery,
    SetFavoriteResult,
    LibraryQueryCounts,
    LibraryQueryResult,
    LibraryAlbumQuery,
    LibraryAlbumRow,
    LibraryAlbumsResult,
    LibraryArtistQuery,
    LibraryArtistRow,
    LibraryArtistsResult,
    ArtistTrackRow,
    ArtistTracksQuery,
    ArtistTracksResult,
    LibrarySelection,
    LibraryBatchAction,
    LibraryActionPreview,
    LibraryActionSummary,
    TrackDetailQuarantine,
    RestoreTrackQuarantineParams,
    RestoreTrackQuarantineResult,
    LibraryMetadataEditFields,
} from './types';

// ==============================================
// SCAN TYPES
// ==============================================

export interface ScanResult {
    success: boolean;
    data?: {
        directory: string;
        total_files: number;
        tracks: ScannedTrackInfo[];
        errors?: { file: string; error: string }[];
    };
    error?: string;
}

export interface ScannedTrackInfo {
    file_path: string;
    file_name: string;
    file_size: number;
    format: string;
    title?: string;
    artist?: string;
    album?: string;
    album_artist?: string;
    track_number?: number;
    disc_number?: number;
    year?: number;
    genre?: string;
    duration_seconds?: number;
    bitrate?: number;
    sample_rate?: number;
    channels?: number;
    has_cover_art: boolean;
}

/**
 * Normalize a paginated library response so missing fields can never crash rendering.
 */
function normalizeLibraryPage(raw: unknown, offset?: number, limit?: number): LibraryPage {
    const rec = asRecord(raw);
    return {
        tracks: asArray<LibraryTrack>(rec?.tracks),
        total: asNumber(rec?.total),
        offset: asNumber(rec?.offset, offset ?? 0),
        limit: asNumber(rec?.limit, limit ?? 0),
        // `get_library` serializa `has_more`; `query_library` (camelCase) `hasMore`.
        has_more: rec?.has_more === true || rec?.hasMore === true,
    };
}

/**
 * Get tracks in the library (paginated)
 */
/**
 * Vacía la biblioteca (pistas, álbumes, artistas, playlists, descargas, sync
 * y revisiones) conservando cuentas y ajustes (#490). Invalida las páginas de
 * biblioteca antes de devolver el control a la vista.
 */
export async function resetLibraryDatabase(): Promise<string> {
    const message = await invokeCommand<string>('reset_database');
    invalidateLibraryPages('library-reset');
    return typeof message === 'string' ? message : 'Library data has been reset.';
}

export async function getLibrary(offset?: number, limit?: number): Promise<LibraryPage> {
    return normalizeLibraryPage(await invokeCommand<unknown>('get_library', { offset, limit }), offset, limit);
}

import type { PlaylistTrackSortBy, PlaylistTrackSortDirection } from './playlists';

/**
 * Get favorite tracks in the library (paginated)
 */
export async function getFavoriteTracks(
    offset?: number,
    limit?: number,
    sortBy?: PlaylistTrackSortBy | null,
    direction?: PlaylistTrackSortDirection | null
): Promise<LibraryPage> {
    const args: Record<string, unknown> = { offset, limit };
    if (sortBy) args.sortBy = sortBy;
    if (direction) args.direction = direction;
    return normalizeLibraryPage(await invokeCommand<unknown>('get_favorite_tracks', args), offset, limit);
}

/**
 * Get all unique favorite track IDs in a single query.
 */
export async function getFavoriteTrackIds(): Promise<number[]> {
    const raw = await invokeCommand<unknown>('get_favorite_track_ids');
    return asArray<number>(raw).filter((id): id is number => typeof id === 'number' && Number.isFinite(id));
}

/**
 * Toggle favorite status of a track
 */
export async function toggleTrackFavorite(trackId: number): Promise<boolean> {
    const state = await invokeCommand<boolean>('toggle_favorite', { trackId });
    recordFavorite('track', trackId, state);
    // L13 (#110): el favorito cambia la fila y el contador de la biblioteca.
    invalidateLibraryPages('favorite');
    return state;
}

/**
 * Set favorite status of a track explicitly
 */
export async function setTrackFavorite(trackId: number, isFavorite: boolean): Promise<boolean> {
    const state = await invokeCommand<boolean>('set_track_favorite', { trackId, isFavorite });
    recordFavorite('track', trackId, state);
    invalidateLibraryPages('favorite');
    return state;
}

/**
 * Get duplicate tracks (by Title + Primary Artist) (paginated)
 */
/**
 * Consulta de biblioteca v2 (L01, issue #98): una fila por pista, filtros
 * AND/OR y orden EN SERVIDOR, paginación offset/limit. Desde #619 no calcula
 * contadores: la vista pide esta página primero y `queryLibraryCounts`
 * después, para que las filas no esperen al contador «por cuenta».
 */
export async function queryLibrary(query: LibraryQuery): Promise<LibraryQueryResult> {
    return normalizeLibraryPage(await invokeCommand<unknown>('query_library', { query }), query.offset, query.limit ?? undefined);
}

/**
 * Contadores de cabecera (#619) en una llamada APARTE de la primera página.
 * Mismo cálculo que antes hacía `queryLibrary`: cada contador se calcula sin
 * su propia dimensión. La vista los pide después de pintar las filas.
 */
export async function queryLibraryCounts(query: LibraryQuery): Promise<LibraryQueryCounts> {
    const counts = asRecord(await invokeCommand<unknown>('query_library_counts', { query })) ?? {};
    return {
        total: asNumber(counts.total),
        favorites: asNumber(counts.favorites),
        downloaded: asNumber(counts.downloaded),
        inPlaylists: asNumber(counts.inPlaylists, asNumber(counts.in_playlists)),
        albums: asNumber(counts.albums),
        artists: asNumber(counts.artists),
        duplicates: asNumber(counts.duplicates),
        quarantine: asNumber(counts.quarantine),
        byService: asArray(counts.byService ?? counts.by_service).map((s) => {
            const rec = asRecord(s) ?? {};
            return {
                serviceId: asNumber(rec.serviceId ?? rec.service_id),
                serviceName: asString(rec.serviceName ?? rec.service_name, ''),
                count: asNumber(rec.count),
            };
        }),
        byAccount: asArray(counts.byAccount ?? counts.by_account).map((a) => {
            const rec = asRecord(a) ?? {};
            const displayName = rec.displayName ?? rec.display_name;
            return {
                accountId: asNumber(rec.accountId ?? rec.account_id),
                displayName: displayName === null || displayName === undefined ? null : asString(displayName, ''),
                serviceName: asString(rec.serviceName ?? rec.service_name, ''),
                count: asNumber(rec.count),
            };
        }),
    };
}

/**
 * Consulta de la pestaña de álbumes (L07, #104): una fila por álbum con
 * pistas vivas, cobertura, cuentas y servicios. Comparte texto, filtros y
 * paginación con `queryLibrary`, pero la agregación y el orden son de álbum.
 */
export async function queryLibraryAlbums(query: LibraryAlbumQuery): Promise<LibraryAlbumsResult> {
    const raw = asRecord(await invokeCommand<unknown>('query_library_albums', { query }));
    const nullableText = (value: unknown): string | null =>
        typeof value === 'string' ? value : null;
    const normalizeAlbum = (album: unknown): LibraryAlbumRow => {
        const rec = asRecord(album) ?? {};
        return {
            albumId: asNumber(rec.albumId ?? rec.album_id),
            title: asString(rec.title, ''),
            artistName: nullableText(rec.artistName ?? rec.artist_name),
            releaseYear: optionalNumber(rec.releaseYear ?? rec.release_year) ?? null,
            trackCount: asNumber(rec.trackCount ?? rec.track_count),
            declaredTracks: optionalNumber(rec.declaredTracks ?? rec.declared_tracks) ?? null,
            downloadedCount: asNumber(rec.downloadedCount ?? rec.downloaded_count),
            queuedCount: asNumber(rec.queuedCount ?? rec.queued_count),
            downloadingCount: asNumber(rec.downloadingCount ?? rec.downloading_count),
            failedCount: asNumber(rec.failedCount ?? rec.failed_count),
            notDownloadedCount: asNumber(rec.notDownloadedCount ?? rec.not_downloaded_count),
            coverage: optionalNumber(rec.coverage) ?? null,
            accounts: asArray(rec.accounts).map((account) => {
                const a = asRecord(account) ?? {};
                return {
                    accountId: asNumber(a.accountId ?? a.account_id),
                    displayName: nullableText(a.displayName ?? a.display_name),
                    serviceName: asString(a.serviceName ?? a.service_name, ''),
                };
            }),
            services: asArray(rec.services).map((service) => {
                const s = asRecord(service) ?? {};
                return {
                    serviceId: asNumber(s.serviceId ?? s.service_id),
                    serviceName: asString(s.serviceName ?? s.service_name, ''),
                };
            }),
            dateAdded: nullableText(rec.dateAdded ?? rec.date_added),
            coverArtUrl: nullableText(rec.coverArtUrl ?? rec.cover_art_url),
        };
    };
    return {
        albums: asArray(raw?.albums).map((album) => normalizeAlbum(album)),
        total: asNumber(raw?.total),
        offset: asNumber(raw?.offset, query.offset ?? 0),
        limit: asNumber(raw?.limit, query.limit ?? 0),
        hasMore: raw?.hasMore === true || raw?.has_more === true,
    };
}

/**
 * Consulta de la pestaña de artistas (L08, #105): una fila por artista con
 * pistas vivas, álbumes, colaboraciones, cuentas y servicios. Comparte texto,
 * filtros y paginación con `queryLibrary`, pero la agregación y el orden son
 * de artista.
 */
export async function queryLibraryArtists(query: LibraryArtistQuery): Promise<LibraryArtistsResult> {
    const raw = asRecord(await invokeCommand<unknown>('query_library_artists', { query }));
    const nullableText = (value: unknown): string | null =>
        typeof value === 'string' ? value : null;
    const normalizeArtist = (artist: unknown): LibraryArtistRow => {
        const rec = asRecord(artist) ?? {};
        return {
            artistId: asNumber(rec.artistId ?? rec.artist_id),
            name: asString(rec.name, ''),
            imageUrl: nullableText(rec.imageUrl ?? rec.image_url),
            trackCount: asNumber(rec.trackCount ?? rec.track_count),
            albumCount: asNumber(rec.albumCount ?? rec.album_count),
            collaborationCount: asNumber(
                rec.collaborationCount ?? rec.collaboration_count
            ),
            accounts: asArray(rec.accounts).map((account) => {
                const a = asRecord(account) ?? {};
                return {
                    accountId: asNumber(a.accountId ?? a.account_id),
                    displayName: nullableText(a.displayName ?? a.display_name),
                    serviceName: asString(a.serviceName ?? a.service_name, ''),
                };
            }),
            services: asArray(rec.services).map((service) => {
                const s = asRecord(service) ?? {};
                return {
                    serviceId: asNumber(s.serviceId ?? s.service_id),
                    serviceName: asString(s.serviceName ?? s.service_name, ''),
                };
            }),
            dateAdded: nullableText(rec.dateAdded ?? rec.date_added),
        };
    };
    return {
        artists: asArray(raw?.artists).map((artist) => normalizeArtist(artist)),
        total: asNumber(raw?.total),
        offset: asNumber(raw?.offset, query.offset ?? 0),
        limit: asNumber(raw?.limit, query.limit ?? 0),
        hasMore: raw?.hasMore === true || raw?.has_more === true,
    };
}

/**
 * Normalizador ÚNICO de una pista del detalle de artista (L08, #336). Lo usan
 * `getArtist` (para `top_tracks`) y `queryLibraryArtistTracks`: el backend
 * serializa ambos por el MISMO `ArtistTrackRow` camelCase de este release, así
 * que no se toleran alias snake_case (era defensa muerta del mismo release).
 */
export function normalizeArtistTrackRow(raw: unknown): ArtistTrackRow {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        title: asString(rec.title, ''),
        album: optionalString(rec.album),
        albumId: optionalNumber(rec.albumId) ?? null,
        durationMs: optionalNumber(rec.durationMs) ?? null,
        explicit: rec.explicit === true,
        collaborators: asArray(rec.collaborators).map((name) => asString(name, '')),
        sources: asArray(rec.sources).map((source) => {
            const s = asRecord(source) ?? {};
            return {
                serviceId: asNumber(s.serviceId),
                serviceName: asString(s.serviceName, ''),
            };
        }),
    };
}

/**
 * Página del detalle de un artista (L08, #105): TODAS sus pistas vivas, con
 * colaboradores y fuentes por servicio. `top_tracks` de `get_artist` es la
 * primera página de esta misma consulta.
 */
export async function queryLibraryArtistTracks(
    query: ArtistTracksQuery
): Promise<ArtistTracksResult> {
    const raw = asRecord(await invokeCommand<unknown>('query_library_artist_tracks', { query }));
    return {
        tracks: asArray(raw?.tracks).map((track) => normalizeArtistTrackRow(track)),
        total: asNumber(raw?.total),
        offset: asNumber(raw?.offset, query.offset ?? 0),
        limit: asNumber(raw?.limit, query.limit ?? 0),
        hasMore: raw?.hasMore === true || raw?.has_more === true,
    };
}

/**
 * Vista previa de una acción por lotes (L05, #102): recuento elegible y
 * motivos de omisión agregados por acción. No escribe nada.
 */
export async function previewLibraryAction(
    selection: LibrarySelection,
    action: LibraryBatchAction
): Promise<LibraryActionPreview> {
    return invokeCommand<LibraryActionPreview>('preview_library_action', { selection, action });
}

/**
 * Ejecuta una acción por lotes. El servidor vuelve a resolver la selección y
 * recalcula la elegibilidad; `expectedTotal`/`expectedEligible` solo sirven
 * para que el resumen declare `recalculated` si el sync cambió la biblioteca.
 */
export async function runLibraryAction(
    selection: LibrarySelection,
    action: LibraryBatchAction,
    expectedTotal?: number | null,
    expectedEligible?: number | null
): Promise<LibraryActionSummary> {
    // #741: descargar va por el único camino de la cola.
    const summary = action.action === 'queue_download'
        ? await enqueueDownloads({
            target: 'selection',
            selection,
            action,
            previewedTotal: expectedTotal ?? null,
            previewedEligible: expectedEligible ?? null,
        })
        : await invokeCommand<LibraryActionSummary>('run_library_action', {
            selection,
            action,
            expectedTotal: expectedTotal ?? null,
            expectedEligible: expectedEligible ?? null,
        });
    // L13 (#110): el lote puede cambiar favoritos, playlists o descargas.
    invalidateLibraryPages('library-action');
    return summary;
}

/**
 * Edición de metadatos por lotes (L06, #465): la vista solo elige los campos
 * y valores; el servidor valida, protege ISRC/MusicBrainz/ids y resuelve las
 * contradicciones de #80 antes de escribir el bloque.
 */
export async function previewLibraryMetadataEdit(
    selection: LibrarySelection,
    fields: LibraryMetadataEditFields
): Promise<LibraryActionPreview> {
    return previewLibraryAction(selection, { action: 'edit_metadata', fields });
}

/** Ejecuta la edición por bloques y devuelve el resumen de L05. */
export async function runLibraryMetadataEdit(
    selection: LibrarySelection,
    fields: LibraryMetadataEditFields,
    expectedTotal?: number | null,
    expectedEligible?: number | null
): Promise<LibraryActionSummary> {
    return runLibraryAction(
        selection,
        { action: 'edit_metadata', fields },
        expectedTotal,
        expectedEligible
    );
}

/**
 * Get library statistics
 */
export async function getLibraryStats(): Promise<LibraryStats> {
    const raw = await invokeCommand<unknown>('get_library_stats');
    return {
        total_tracks: pickNumber(raw, ['total_tracks', 'totalTracks']),
        total_artists: pickNumber(raw, ['total_artists', 'totalArtists']),
        total_albums: pickNumber(raw, ['total_albums', 'totalAlbums']),
        total_downloads: pickNumber(raw, ['total_downloads', 'totalDownloads']),
        queued_downloads: pickNumber(raw, ['queued_downloads', 'queuedDownloads']),
        active_downloads: pickNumber(raw, ['active_downloads', 'activeDownloads']),
        library_entries: pickNumber(raw, ['library_entries', 'libraryEntries']),
        playlists: pickNumber(raw, ['playlists']),
        services_with_data: pickNumber(raw, ['services_with_data', 'servicesWithData']),
    };
}

/**
 * Catálogo local MusicBrainz (mb_dump_*): tipos y wrappers de los comandos
 * `import_mb_dump` / `get_mb_dump_state` (issues #264 punto 1). Los campos
 * llegan con las claves snake_case de los structs Rust.
 */
export interface MbDumpImportCounts {
    recording: number;
    artist: number;
    artist_credit_name: number;
    isrc: number;
}

export interface MbDumpImportState {
    dump_path: string;
    dump_timestamp: string;
    schema_version: number;
    recording_rows: number;
    isrc_rows: number;
    artist_rows: number;
    artist_credit_name_rows: number;
    status: 'importing' | 'completed' | 'failed';
    error: string | null;
    imported_at: string | null;
}

export interface MbDumpProgress {
    table: string;
    rows: number;
    expected: number;
}

/**
 * Importa un mbdump legacy de MusicBrainz al catálogo local. Larga: resuelve
 * al terminar; el progreso llega por el evento MB_DUMP_PROGRESS.
 */
export async function importMbDump(dumpPath: string): Promise<MbDumpImportCounts> {
    const counts = await invokeCommand<MbDumpImportCounts>('import_mb_dump', { dumpPath });
    // L13 (#110): el catálogo importado enriquece las pistas ya listadas.
    invalidateLibraryPages('import');
    return counts;
}

/**
 * Último intento de importación del catálogo; null si nunca se importó.
 */
export async function getMbDumpImportState(): Promise<MbDumpImportState | null> {
    return invokeCommand<MbDumpImportState | null>('get_mb_dump_state');
}

/**
 * Search tracks using FTS5 (paginated)
 */
export async function searchTracks(
    query: string,
    offset?: number,
    limit?: number,
    scope?: 'artist' | 'genre'
): Promise<SearchResult> {
    return normalizeLibraryPage(await invokeCommand<unknown>('search_tracks', { query, offset, limit, scope }), offset, limit);
}

/**
 * Get all playlists
 */
export async function getPlaylists(): Promise<Playlist[]> {
    const raw = await invokeCommand<unknown>('get_playlists');
    return asArray<Playlist>(raw).map((playlist) => ({
        ...playlist,
        name: displayPlaylistName(playlist.name),
    }));
}

/**
 * Get tracks in a playlist (paginated)
 */
export async function getPlaylistTracks(
    playlistId: number,
    offset?: number,
    limit?: number,
    sortBy?: PlaylistTrackSortBy | null,
    direction?: PlaylistTrackSortDirection | null
): Promise<LibraryPage> {
    const args: Record<string, unknown> = {
        playlistId: playlistId,
        offset,
        limit,
    };
    if (sortBy) args.sortBy = sortBy;
    if (direction) args.direction = direction;
    return normalizeLibraryPage(
        await invokeCommand<unknown>('get_local_playlist_tracks', args),
        offset,
        limit
    );
}

/**
 * Get missing-download track IDs for a playlist in a single query.
 */
export async function getPlaylistMissingDownloadTrackIds(playlistId: number): Promise<number[]> {
    const raw = await invokeCommand<unknown>('get_playlist_missing_download_track_ids', { playlistId });
    return asArray<number>(raw).filter((id): id is number => typeof id === 'number' && Number.isFinite(id));
}

/**
 * Get lightweight playback queue rows for all tracks in a playlist in one query.
 */
export async function getPlaylistQueueTracks(playlistId: number): Promise<QueueTrack[]> {
    const raw = await invokeCommand<unknown>('get_playlist_queue_tracks', { playlistId });
    return asArray<QueueTrack>(raw);
}

/**
 * Get all live track IDs for an artist in a single query.
 */
export async function getArtistTrackIds(artistId: number): Promise<number[]> {
    const raw = await invokeCommand<unknown>('get_artist_track_ids', { artistId });
    return asArray<number>(raw).filter((id): id is number => typeof id === 'number' && Number.isFinite(id));
}

/**
 * Get lightweight playback queue rows for all live tracks of an artist in one query.
 */
export async function getArtistQueueTracks(artistId: number): Promise<QueueTrack[]> {
    const raw = await invokeCommand<unknown>('get_artist_queue_tracks', { artistId });
    return asArray<QueueTrack>(raw);
}

/**
 * Add tracks to a playlist
 * @param playlistId - The ID of the playlist to add tracks to
 * @param trackIds - Array of track IDs to add
 * @returns Success message with count of tracks added
 */
export async function addToPlaylist(playlistId: number, trackIds: number[]): Promise<string> {
    const result = await invokeCommand<string>('add_to_playlist', { playlistId, trackIds });
    invalidateLibraryPages('playlist');
    return result;
}

/**
 * Create a new local playlist
 * @param accountId - The account ID to associate the playlist with
 * @param name - Name of the new playlist
 * @param description - Optional description
 * @returns The ID of the newly created playlist
 */
export async function createPlaylist(
    accountId: number,
    name: string,
    description?: string
): Promise<number> {
    const id = await invokeCommand<unknown>('create_playlist', { accountId, name, description });
    invalidateLibraryPages('playlist');
    return typeof id === 'number' ? id : 0;
}

// ==============================================
// LOCAL LIBRARY SCAN COMMANDS
// ==============================================

export interface LocalSyncOptions {
    recursive?: boolean;
    autoResolveDuplicates?: boolean;
}

export interface LocalSyncReport {
    success: boolean;
    cancelled?: boolean;
    directory: string;
    total_scanned: number;
    imported: number;
    duplicates_matched: number;
    duplicates_skipped: number;
    errors: string[];
}

export interface LocalSyncProgressPayload {
    phase: 'scanning' | 'importing' | 'resolving' | 'completed' | 'cancelled' | string;
    directory: string;
    processed: number;
    total: number;
    scanned: number;
    imported: number;
    duplicates_matched: number;
    duplicates_skipped: number;
}

/**
 * Scan a directory for audio files
 */
export async function scanLocalLibrary(
    directory: string,
    options?: {
        recursive?: boolean;
        limit?: number;
    }
): Promise<ScanResult> {
    return invokeCommand<ScanResult>('scan_local_library', {
        directory,
        recursive: options?.recursive ?? true,
        limit: options?.limit ?? null,
    });
}

/**
 * Scan a directory for audio files with progress events
 *
 * FE-6: `watchForChanges` launches a backend auto-rescan watcher for the
 * directory; `skipSmallFiles` makes the scanner skip files under 1 MB.
 * Both mirror the checkboxes of the "Add Local Library Path" dialog.
 */
export async function scanLocalLibraryWithProgress(
    directory: string,
    options?: {
        recursive?: boolean;
        watchForChanges?: boolean;
        skipSmallFiles?: boolean;
    }
): Promise<ScanResult> {
    return invokeCommand<ScanResult>('scan_local_library_with_progress', {
        directory,
        recursive: options?.recursive ?? true,
        watchForChanges: options?.watchForChanges ?? false,
        skipSmallFiles: options?.skipSmallFiles ?? false,
    });
}

/**
 * Synchronize a local directory into the library as a first-class service.
 * F-01 & F-02: Performs filesystem scanning, duplicate detection, metadata scoring (SC-03),
 * physical audio relinking, and duplicate resolution.
 */
export async function syncLocalLibrary(
    directory: string,
    options?: LocalSyncOptions
): Promise<LocalSyncReport> {
    try {
        const report = await invokeCommand<LocalSyncReport>('sync_local_library_cmd', {
            directory,
            recursive: options?.recursive ?? true,
        });

        if (report?.success && !report?.cancelled && options?.autoResolveDuplicates) {
            // This option modifies the WHOLE library, not just the imported
            // folder. It is kept as an explicit option, off by
            // default; it must not run silently on every import.
            try {
                await invokeCommand<unknown>('auto_resolve_duplicates');
            } catch (error) {
                report.errors.push(`Automatic duplicate resolution failed: ${formatActionError(error)}`);
            }
        }

        return report;
    } catch (e: unknown) {
        return {
            success: false,
            cancelled: false,
            directory,
            total_scanned: 0,
            imported: 0,
            duplicates_matched: 0,
            duplicates_skipped: 0,
            errors: [formatActionError(e)],
        };
    }
}

/**
 * Request cooperative cancellation of an in-flight local library sync.
 */
export async function cancelLocalLibrarySync(): Promise<boolean> {
    return invokeCommand<boolean>('cancel_local_library_sync_cmd');
}

/**
 * Remove a single track from the library
 */
export async function removeTrack(trackId: number): Promise<void> {
    await invokeCommand<void>('remove_track', { trackId });
    invalidateLibraryPages('manual');
}

/**
 * FE-6: stop the auto-rescan watcher of a library path (if any).
 * @returns true when a watcher existed and was stopped.
 */
export async function stopLibraryWatcher(directory: string): Promise<boolean> {
    return invokeCommand<boolean>('stop_library_watcher_command', { directory });
}

/**
 * Bulk remove tracks from the library
 */
export async function bulkRemoveTracks(trackIds: number[]): Promise<number> {
    const removed = await invokeCommand<unknown>('bulk_remove_tracks', { trackIds });
    invalidateLibraryPages('manual');
    return typeof removed === 'number' ? removed : 0;
}

/**
 * Toggle favorite status of a track
 * @returns The new favorite state (true = favorited)
 */
export async function toggleFavorite(trackId: number): Promise<boolean> {
    const state = await invokeCommand<boolean>('toggle_favorite', { trackId });
    recordFavorite('track', trackId, state);
    invalidateLibraryPages('favorite');
    return state;
}

/**
 * Open the file explorer and reveal the track's file
 */
export async function showInFolder(trackId: number): Promise<void> {
    return invokeCommand<void>('show_in_folder', { trackId });
}

/**
 * Get metadata for a single audio file
 */
export async function getLocalTrackMetadata(filePath: string): Promise<ScanResult> {
    return invokeCommand<ScanResult>('get_local_track_metadata', { filePath });
}

/**
 * Get album detail with tracks
 */
export async function getAlbum(albumId: number): Promise<AlbumDetail> {
    return invokeCommand<AlbumDetail>('get_album', {
        albumId: albumId,
    });
}

/**
 * Get artist detail with albums and top tracks.
 *
 * `top_tracks` pasa por [`normalizeArtistTrackRow`], el mismo normalizador que
 * usa `queryLibraryArtistTracks` (#336): la vista no normaliza pistas.
 */
export async function getArtist(artistId: number): Promise<ArtistDetail> {
    const raw = await invokeCommand<unknown>('get_artist', { artistId: artistId });
    const rec = asRecord(raw) ?? {};
    const detail = rec as unknown as ArtistDetail;
    return {
        ...detail,
        top_tracks: asArray(rec.top_tracks).map((track) => normalizeArtistTrackRow(track)),
        tracks_total: optionalNumber(rec.tracks_total),
    };
}

/**
 * Get top artists by track count
 */
export async function getTopArtists(limit: number = 5): Promise<TopArtist[]> {
    const raw = await invokeCommand<unknown>('get_top_artists', { limit });
    return asArray<TopArtist>(raw);
}


// ==============================================
// FAVORITES (contracts verified against src-tauri/src/commands/favorites.rs)
// ==============================================

export interface FavoriteTrackItem {
    id: number;
    service_track_id?: string;
    title?: string;
    artist?: string;
    album?: string | null;
    isrc?: string | null;
    cover_art_url?: string | null;
    service?: string;
    favorited_at?: string | null;
    /** L-67: servicios donde está marcado de verdad (tabla `favorites`). */
    favorite_services?: string[];
    /** L-65: corazón guardado solo en Syncify (ningún servicio lo aceptó). */
    local_only?: boolean;
    /** C-43: la pista es explícita. */
    explicit?: boolean;
    /** L-85: duración en milisegundos. */
    duration_ms?: number | null;
}

export interface FavoriteAlbumItem {
    id: number;
    service_album_id?: string;
    title?: string;
    artist?: string;
    upc?: string | null;
    cover_art_url?: string | null;
    service?: string;
    total_tracks?: number | null;
    release_date?: string | null;
    favorited_at?: string | null;
    /** L-67: servicios donde está marcado de verdad (tabla `favorites`). */
    favorite_services?: string[];
    /** L-65: corazón guardado solo en Syncify (ningún servicio lo aceptó). */
    local_only?: boolean;
}

export interface FavoriteArtistItem {
    id: number;
    service_artist_id?: string;
    name?: string;
    image_url?: string | null;
    service?: string;
    favorited_at?: string | null;
    /** L-67: servicios donde está marcado de verdad (tabla `favorites`). */
    favorite_services?: string[];
    /** L-65: corazón guardado solo en Syncify (ningún servicio lo aceptó). */
    local_only?: boolean;
}

export interface FavoritesSyncResult {
    service?: string;
    item_type?: string;
    total_found?: number;
    imported?: number;
    cached?: number;
    message?: string;
    /** Títulos de los favoritos que el servicio devolvió y no se pudieron guardar. */
    unsaved?: string[];
}

export interface PushFavoriteResponse {
    service?: string;
    item_type?: string;
    service_item_id?: string;
    is_favorite?: boolean;
    status?: string;
    message?: string;
}

/**
 * Get favorite tracks with optional service filter
 */
export async function getFavoritesTracks(service?: string, offset?: number, limit?: number, search?: string, sort?: string): Promise<FavoriteTrackItem[]> {
    const raw = await invokeCommand<unknown>('get_favorites_tracks', { service, offset, limit, search, sort });
    return asArray<FavoriteTrackItem>(raw);
}

/**
 * Get favorite albums with optional service filter.
 * `includeStubs` (P16 #147): los favoritos importados por sync llegan como
 * stubs hasta que su tracklist se expande; ocultarlos haría mentir la vista,
 * así que Favoritos los pide y marca los sin pistas.
 */
export async function getFavoritesAlbums(service?: string, offset?: number, limit?: number, includeStubs?: boolean, search?: string): Promise<FavoriteAlbumItem[]> {
    const raw = await invokeCommand<unknown>('get_favorites_albums', { service, offset, limit, includeStubs, search });
    return asArray<FavoriteAlbumItem>(raw);
}

/**
 * Get favorite artists with optional service filter
 */
export async function getFavoritesArtists(service?: string, offset?: number, limit?: number, search?: string): Promise<FavoriteArtistItem[]> {
    const raw = await invokeCommand<unknown>('get_favorites_artists', { service, offset, limit, search });
    return asArray<FavoriteArtistItem>(raw);
}

/**
 * Sync favorites from a service
 */
export async function syncFavorites(service: string, favType?: string, accountId?: number | null): Promise<FavoritesSyncResult> {
    const raw = await invokeCommand<unknown>('sync_favorites', { service, favType, accountId: accountId ?? null });
    return {
        service: asString(pick(raw, ['service'])),
        item_type: asString(pick(raw, ['item_type', 'itemType'])),
        total_found: pickNumber(raw, ['total_found', 'totalFound']),
        imported: pickNumber(raw, ['imported']),
        cached: pickNumber(raw, ['cached']),
        message: asString(pick(raw, ['message'])),
        unsaved: pickArray<unknown>(raw, ['failed']).map(item => asString(pick(item, ['title']))),
    };
}

/** «3 favorites could not be saved (A, B…)», o `null` si se guardaron todos. */
export function unsavedFavoritesNote(result: FavoritesSyncResult): string | null {
    const titles = result.unsaved ?? [];
    if (titles.length === 0) return null;
    const names = titles.filter(Boolean).slice(0, 3).join(', ');
    const rest = titles.length > 3 ? '…' : '';
    return `${titles.length} favorite${titles.length === 1 ? '' : 's'} could not be saved${names ? ` (${names}${rest})` : ''}`;
}

/**
 * L-65 / C-01: fija el corazón (no lo invierte a ciegas) y lo lleva a los
 * servicios enlazados; si ninguno lo acepta queda como «Local favorite».
 */
export async function setFavorite(
    entityType: 'track' | 'album' | 'artist',
    entityId: number,
    isFavorite: boolean,
): Promise<SetFavoriteResult> {
    const result = await invokeCommand<SetFavoriteResult>('set_favorite', { entityType, entityId, isFavorite });
    recordFavorite(entityType, entityId, result?.isFavorite ?? isFavorite);
    invalidateLibraryPages('favorite');
    return result;
}

/**
 * Toggle favorite status of an album
 */
export async function toggleAlbumFavorite(albumId: number): Promise<boolean> {
    const state = await invokeCommand<boolean>('toggle_album_favorite', { albumId });
    recordFavorite('album', albumId, state);
    invalidateLibraryPages('favorite');
    return state;
}

/**
 * Toggle favorite status of an artist
 */
export async function toggleArtistFavorite(artistId: number): Promise<boolean> {
    const state = await invokeCommand<boolean>('toggle_artist_favorite', { artistId });
    recordFavorite('artist', artistId, state);
    invalidateLibraryPages('favorite');
    return state;
}

/**
 * Push favorite update to external service
 */
export async function pushFavoriteToService(
    service: string,
    itemType: string,
    serviceItemId: string,
    isFavorite: boolean
): Promise<PushFavoriteResponse> {
    const raw = await invokeCommand<unknown>('push_favorite_to_service', {
        service,
        itemType,
        serviceItemId,
        isFavorite,
    });
    return {
        service: asString(pick(raw, ['service'])),
        item_type: asString(pick(raw, ['item_type', 'itemType'])),
        service_item_id: asString(pick(raw, ['service_item_id', 'serviceItemId'])),
        is_favorite: pick(raw, ['is_favorite', 'isFavorite']) === true,
        status: asString(pick(raw, ['status'])),
        message: asString(pick(raw, ['message'])),
    };
}




/**
 * Reorder download queue (drag-and-drop)
 */
export async function reorderQueue(queueIds: number[]): Promise<void> {
    return invokeCommand<void>('reorder_queue', { queueIds });
}

/**
 * Retry failed download(s)
 */
export async function retryFailed(queueId?: number): Promise<number> {
    const retried = await invokeCommand<unknown>('retry_failed', { queueId });
    return typeof retried === 'number' ? retried : 0;
}

/**
 * Cancel a download
 */
export async function cancelDownload(queueId: number): Promise<void> {
    return invokeCommand<void>('cancel_download', { queueId });
}

/**
 * Clear completed downloads
 */
export async function clearCompleted(status?: string): Promise<number> {
    const cleared = await invokeCommand<unknown>('clear_completed', { status });
    return typeof cleared === 'number' ? cleared : 0;
}

export interface EnrichmentStatus {
    is_paused: boolean;
    active_jobs: number;
    pending_count: number;
    completed_count: number;
    failed_count: number;
}

/**
 * Start background enrichment worker
 */
export async function startEnrichmentWorker(): Promise<void> {
    return invokeCommand<void>('start_enrichment_worker');
}

/**
 * Pause background enrichment worker
 */
export async function pauseEnrichmentWorker(): Promise<void> {
    return invokeCommand<void>('pause_enrichment_worker');
}

/**
 * Resume background enrichment worker
 */
export async function resumeEnrichmentWorker(): Promise<void> {
    return invokeCommand<void>('resume_enrichment_worker');
}

/**
 * Get background enrichment status
 */
export async function getEnrichmentStatus(): Promise<EnrichmentStatus> {
    const raw = await invokeCommand<unknown>('get_enrichment_status');
    return {
        is_paused: pick(raw, ['is_paused', 'isPaused']) === true,
        active_jobs: pickNumber(raw, ['active_jobs', 'activeJobs']),
        pending_count: pickNumber(raw, ['pending_count', 'pendingCount']),
        completed_count: pickNumber(raw, ['completed_count', 'completedCount']),
        failed_count: pickNumber(raw, ['failed_count', 'failedCount']),
    };
}

export interface QueueAuditReport {
    total_items: number;
    ready_count: number;
    source_locked_count: number;
    legacy_unresolved_count: number;
    stale_source_count: number;
    ambiguous_source_count: number;
    source_identity_missing_count: number;
    completed_count: number;
    failed_count: number;
    downloading_count: number;
    /** Ficheros que existen en disco para las filas completadas. */
    audio_files: number;
    lrc_files: number;
    cover_files: number;
    booklet_files: number;
}

export async function auditDownloadQueue(): Promise<QueueAuditReport> {
    const raw = await invokeCommand<unknown>('audit_download_queue');
    return {
        total_items: pickNumber(raw, ['total_items', 'totalItems']),
        ready_count: pickNumber(raw, ['ready_count', 'readyCount']),
        source_locked_count: pickNumber(raw, ['source_locked_count', 'sourceLockedCount']),
        legacy_unresolved_count: pickNumber(raw, ['legacy_unresolved_count', 'legacyUnresolvedCount']),
        stale_source_count: pickNumber(raw, ['stale_source_count', 'staleSourceCount']),
        ambiguous_source_count: pickNumber(raw, ['ambiguous_source_count', 'ambiguousSourceCount']),
        source_identity_missing_count: pickNumber(raw, ['source_identity_missing_count', 'sourceIdentityMissingCount']),
        completed_count: pickNumber(raw, ['completed_count', 'completedCount']),
        failed_count: pickNumber(raw, ['failed_count', 'failedCount']),
        downloading_count: pickNumber(raw, ['downloading_count', 'downloadingCount']),
        audio_files: pickNumber(raw, ['audio_files', 'audioFiles']),
        lrc_files: pickNumber(raw, ['lrc_files', 'lrcFiles']),
        cover_files: pickNumber(raw, ['cover_files', 'coverFiles']),
        booklet_files: pickNumber(raw, ['booklet_files', 'bookletFiles']),
    };
}

export interface IntegrityAuditReport {
    total_tracks_scanned: number;
    verified_files: number;
    missing_files: string[];
    orphan_files: string[];
    corrupt_or_zero_byte_files: string[];
    abandoned_staging_files: string[];
    database_inconsistencies: string[];
    is_healthy: boolean;
    timestamp: string;
}

export interface IntegrityRepairResult {
    purged_staging_files: number;
    cleaned_database_entries: number;
    message: string;
}

/**
 * Run a full physical and database library integrity audit
 */
export async function runIntegrityAudit(downloadDir?: string): Promise<IntegrityAuditReport> {
    const raw = await invokeCommand<unknown>('run_integrity_audit', { downloadDir });
    return {
        total_tracks_scanned: pickNumber(raw, ['total_tracks_scanned', 'totalTracksScanned']),
        verified_files: pickNumber(raw, ['verified_files', 'verifiedFiles']),
        missing_files: pickArray<string>(raw, ['missing_files', 'missingFiles']),
        orphan_files: pickArray<string>(raw, ['orphan_files', 'orphanFiles']),
        corrupt_or_zero_byte_files: pickArray<string>(raw, ['corrupt_or_zero_byte_files', 'corruptOrZeroByteFiles']),
        abandoned_staging_files: pickArray<string>(raw, ['abandoned_staging_files', 'abandonedStagingFiles']),
        database_inconsistencies: pickArray<string>(raw, ['database_inconsistencies', 'databaseInconsistencies']),
        is_healthy: pick(raw, ['is_healthy', 'isHealthy']) === true,
        timestamp: asString(pick(raw, ['timestamp'])),
    };
}

/**
 * Repair detected library integrity issues
 */
export async function repairIntegrityIssues(stagingFilesToPurge?: string[]): Promise<IntegrityRepairResult> {
    const raw = await invokeCommand<unknown>('repair_integrity_issues', { stagingFilesToPurge });
    return {
        purged_staging_files: pickNumber(raw, ['purged_staging_files', 'purgedStagingFiles']),
        cleaned_database_entries: pickNumber(raw, ['cleaned_database_entries', 'cleanedDatabaseEntries']),
        message: asString(pick(raw, ['message'])),
    };
}

export type ReconciliationScope =
    | { type: 'all' }
    | { type: 'selected_download_ids'; value: number[] }
    | { type: 'selected_root'; value: string };

export type MissingFilePolicy = 'report_only' | 'mark_missing' | 'delete_record';
export type OrphanPolicy = 'report_only' | 'relink_if_exact_identity' | 'ignore';
export type StagingPolicy = 'report_only' | 'purge_safe_residuals';

export interface ReconciliationOptions {
    dryRun?: boolean;
    scope?: ReconciliationScope;
    missingFilePolicy?: MissingFilePolicy;
    orphanPolicy?: OrphanPolicy;
    stagingPolicy?: StagingPolicy;
    confirmDelete?: boolean;
    baseFolderOverride?: string;
}

export interface ReconciliationActionItem {
    actionType: string;
    target: string;
    details: string;
    trackId?: number;
    downloadId?: number;
    service?: string;
    executed: boolean;
}

export interface ReconciliationStats {
    totalDownloadRecords: number;
    physicalAudioFiles: number;
    missingFileRecords: number;
    orphanFilesCount: number;
    stagingResidualsCount: number;
}

export interface LibraryReconciliationReport {
    reportId: string;
    timestamp: string;
    dryRun: boolean;
    scope: ReconciliationScope;
    missingPolicy: MissingFilePolicy;
    orphanPolicy: OrphanPolicy;
    stagingPolicy: StagingPolicy;
    backupId?: string;
    backupPath?: string;
    backupSha256?: string;
    purgedMissing: number;
    relinkedOrphans: number;
    cleanedStagingResiduals: number;
    verifiedTotal: number;
    orphanFiles: string[];
    missingFiles: string[];
    ambiguousOrphans: string[];
    plannedActions: ReconciliationActionItem[];
    executedActions: ReconciliationActionItem[];
    failures: string[];
    beforeStats: ReconciliationStats;
    afterStats: ReconciliationStats;
}

/**
 * Reconciles physical audio files on disk with the runtime `downloads` SQLite table
 */
export async function reconcileLibraryPhysicalState(
    options?: ReconciliationOptions
): Promise<LibraryReconciliationReport> {
    return invokeCommand<LibraryReconciliationReport>('reconcile_library_physical_state', { options });
}

export interface ExportLibraryResult {
    file_path: string;
    tracks_count: number;
    albums_count: number;
    artists_count: number;
    playlists_count: number;
    file_size_bytes: number;
    checksum: string;
}

export interface ImportLibraryResult {
    tracks_imported: number;
    albums_imported: number;
    artists_imported: number;
    playlists_imported: number;
    favorites_restored: number;
    /** Filas de ajustes restauradas del manifest v2 (0 en manifests v1). */
    settings_rows_restored: number;
    /** Cuentas aplicadas desde el manifest v2, siempre sin sesión. */
    accounts_restored: number;
    /**
     * Servicios de las cuentas restauradas sin credenciales: piden
     * reautenticar al terminar la restauración (ADR-0007 decisión 11).
     */
    accounts_awaiting_reauth: string[];
    message: string;
}

/**
 * Export library to a portable JSON backup file
 */
export async function exportLibrary(outputPath?: string): Promise<ExportLibraryResult> {
    const raw = await invokeCommand<unknown>('export_library', { outputPath });
    return {
        file_path: asString(pick(raw, ['file_path', 'filePath'])),
        tracks_count: pickNumber(raw, ['tracks_count', 'tracksCount']),
        albums_count: pickNumber(raw, ['albums_count', 'albumsCount']),
        artists_count: pickNumber(raw, ['artists_count', 'artistsCount']),
        playlists_count: pickNumber(raw, ['playlists_count', 'playlistsCount']),
        file_size_bytes: pickNumber(raw, ['file_size_bytes', 'fileSizeBytes']),
        checksum: asString(pick(raw, ['checksum'])),
    };
}

/**
 * Import and restore library from a backup JSON file
 */
export async function importLibrary(filePath: string, ignoreChecksumError?: boolean): Promise<ImportLibraryResult> {
    const raw = await invokeCommand<unknown>('import_library', { filePath, ignoreChecksumError });
    return {
        tracks_imported: pickNumber(raw, ['tracks_imported', 'tracksImported']),
        albums_imported: pickNumber(raw, ['albums_imported', 'albumsImported']),
        artists_imported: pickNumber(raw, ['artists_imported', 'artistsImported']),
        playlists_imported: pickNumber(raw, ['playlists_imported', 'playlistsImported']),
        favorites_restored: pickNumber(raw, ['favorites_restored', 'favoritesRestored']),
        settings_rows_restored: pickNumber(raw, ['settings_rows_restored', 'settingsRowsRestored']),
        accounts_restored: pickNumber(raw, ['accounts_restored', 'accountsRestored']),
        accounts_awaiting_reauth: pickArray<string>(raw, ['accounts_awaiting_reauth', 'accountsAwaitingReauth'])
            .filter((service): service is string => typeof service === 'string' && service.trim().length > 0),
        message: asString(pick(raw, ['message'])),
    };
}

export interface SearchResultTrack {
    id: number;
    title: string;
    artist_name?: string;
    album_name?: string;
    album_id?: number;
    duration_ms?: number;
    isrc?: string;
    is_favorite: boolean;
    services?: string;
    quality?: string;
    download_status: string;
}

export interface SearchResultAlbum {
    id: number;
    title: string;
    artist_name?: string;
    release_year?: number;
    cover_art_url?: string;
    track_count: number;
    is_favorite: boolean;
}

export interface SearchResultArtist {
    id: number;
    name: string;
    is_favorite: boolean;
    track_count: number;
    album_count: number;
}

export interface SearchResultPlaylist {
    id: number;
    name: string;
    description?: string;
    track_count: number;
    service_name?: string;
}

export interface UnifiedSearchResult {
    query: string;
    tracks: SearchResultTrack[];
    albums: SearchResultAlbum[];
    artists: SearchResultArtist[];
    playlists: SearchResultPlaylist[];
    total_tracks: number;
    total_albums: number;
    total_artists: number;
    total_playlists: number;
}

export interface SearchLibraryParams {
    query: string;
    entity_type?: string;
    service?: string;
    only_favorites?: boolean;
    download_status?: string;
    offset?: number;
    limit?: number;
}

/**
 * High-performance unified search across library
 */
export async function searchLibrary(params: SearchLibraryParams): Promise<UnifiedSearchResult> {
    const raw = await invokeCommand<unknown>('search_library', { params });
    return {
        query: asString(pick(raw, ['query'])),
        tracks: asArray<SearchResultTrack>(pick(raw, ['tracks'])).filter((t) => asRecord(t) !== null),
        albums: asArray<SearchResultAlbum>(pick(raw, ['albums'])).filter((a) => asRecord(a) !== null),
        artists: asArray<SearchResultArtist>(pick(raw, ['artists'])).filter((a) => asRecord(a) !== null),
        playlists: asArray<SearchResultPlaylist>(pick(raw, ['playlists']))
            .filter((p) => asRecord(p) !== null)
            .map((p) => ({ ...p, name: displayPlaylistName(p.name) })),
        total_tracks: pickNumber(raw, ['total_tracks', 'totalTracks']),
        total_albums: pickNumber(raw, ['total_albums', 'totalAlbums']),
        total_artists: pickNumber(raw, ['total_artists', 'totalArtists']),
        total_playlists: pickNumber(raw, ['total_playlists', 'totalPlaylists']),
    };
}

export async function getTopGenres(limit: number = 10): Promise<TopGenre[]> {
    const raw = await invokeCommand<unknown>('get_top_genres', { limit });
    return asArray<TopGenre>(raw);
}

export async function getAudioQualityDistribution(): Promise<QualityBucket[]> {
    const raw = await invokeCommand<unknown>('get_audio_quality_distribution');
    return asArray<QualityBucket>(raw);
}

/**
 * Fetch detailed per-provider source availability for a track
 */
export async function getTrackSourcesAvailability(trackId: number): Promise<TrackSourceAvailability[]> {
    const raw = await invokeCommand<unknown>('get_track_sources_availability', { trackId });
    return asArray<TrackSourceAvailability>(raw);
}

/**
 * Perform non-destructive availability check for a track
 */
export async function checkTrackAvailability(trackId: number, service?: string): Promise<TrackSourceAvailability[]> {
    const raw = await invokeCommand<unknown>('check_track_availability', { trackId, service });
    return asArray<TrackSourceAvailability>(raw);
}

/**
 * Perform non-destructive availability check for a batch of tracks
 */
export async function checkTracksAvailability(trackIds: number[]): Promise<Record<number, TrackSourceAvailability[]>> {
    const raw = await invokeCommand<unknown>('check_tracks_availability', { trackIds });
    const rec = asRecord(raw);
    if (!rec) return {};
    const result: Record<number, TrackSourceAvailability[]> = {};
    for (const [key, value] of Object.entries(rec)) {
        const trackId = Number(key);
        if (!Number.isFinite(trackId)) continue;
        result[trackId] = asArray<TrackSourceAvailability>(value).filter((s) => asRecord(s) !== null);
    }
    return result;
}

// ==============================================
// S176Q: ENQUEUE TRACKS & QUEUE RECONCILIATION
// ==============================================

export interface PreflightExclusion {
    track_id?: number;
    title?: string;
    artist?: string | null;
    status?: string;
    skip_reason?: string;
}

export interface QueueReconciliationSummary {
    selected: number;
    eligible: number;
    enqueued: number;
    already_downloaded: number;
    already_queued: number;
    no_download_provider: number;
    rejected_quality: number;
    requires_auth: number;
    stale_source: number;
    deduplicated: number;
    skipped: number;
}

export interface QueueReconciliationReport {
    selected: number;
    eligible: number;
    excluded_preflight: number;
    pending: number;
    active: number;
    completed: number;
    failed: number;
    skipped: number;
    exclusions: PreflightExclusion[];
    breakdown_by_reason: Record<string, number>;
}

/**
 * Map quality settings to canonical SQLite CHECK values ('hires', 'lossless', 'high', 'any')
 */
export function normalizeQualityPreference(quality?: string): string | undefined {
    if (!quality) return undefined;
    const s = quality.trim().toLowerCase();
    if (s === 'hi_res_lossless' || s === 'hires' || s === 'hi_res' || s === 'hi-res' || s === 'hires_lossless') {
        return 'hires';
    }
    if (s === 'lossless' || s === 'cd' || s === 'flac') {
        return 'lossless';
    }
    if (s === 'high' || s === '320' || s === '320kbps' || s === 'aac' || s === 'mp3') {
        return 'high';
    }
    if (s === 'any' || s === 'best' || s === 'auto') {
        return 'any';
    }
    return undefined;
}

/**
 * Reconcile queue state with preflight and runtime execution stats (S176Q)
 */
export async function reconcileQueue(
    selectedTrackIds?: number[]
): Promise<QueueReconciliationReport> {
    const raw = await invokeCommand<unknown>('reconcile_queue', {
        selectedTrackIds,
    });

    // Rust struct is camelCase (`excludedPreflight`, `breakdownByReason`).
    const breakdownRaw = asRecord(pick(raw, ['breakdown_by_reason', 'breakdownByReason']));
    const breakdown_by_reason: Record<string, number> = {};
    if (breakdownRaw) {
        for (const [reason, count] of Object.entries(breakdownRaw)) {
            if (typeof count === 'number' && Number.isFinite(count)) {
                breakdown_by_reason[reason] = count;
            }
        }
    }

    return {
        selected: pickNumber(raw, ['selected']),
        eligible: pickNumber(raw, ['eligible']),
        excluded_preflight: pickNumber(raw, ['excludedPreflight', 'excluded_preflight']),
        pending: pickNumber(raw, ['pending']),
        active: pickNumber(raw, ['active']),
        completed: pickNumber(raw, ['completed']),
        failed: pickNumber(raw, ['failed']),
        skipped: pickNumber(raw, ['skipped']),
        exclusions: pickArray<PreflightExclusion>(raw, ['exclusions']).map((e) => ({
            track_id: optionalNumber(pick(e, ['track_id', 'trackId'])),
            title: asString(pick(e, ['title'])),
            artist: (pick(e, ['artist']) as string | null | undefined) ?? null,
            status: asString(pick(e, ['status'])),
            skip_reason: asString(pick(e, ['skip_reason', 'skipReason'])),
        })),
        breakdown_by_reason,
    };
}

// ==============================================
// LIBRARY MAINTENANCE (IN-5: exposed backend capabilities)
// ==============================================

/** Track metadata incl. import sources (matches Rust TrackMetadata of get_track_metadata). */
export interface TrackMetadataWithSources {
    track_id: number;
    title: string;
    artist_name: string | null;
    artist_id: number | null;
    album_name: string | null;
    album_id: number | null;
    duration_ms: number | null;
    track_number: number | null;
    disc_number: number | null;
    isrc: string | null;
    explicit: boolean | null;
    genre: string | null;
    bpm: number | null;
    is_favorite?: boolean;
    musical_key: string | null;
    release_year: number | null;
    musicbrainz_id: string | null;
    cover_art_url: string | null;
    file_path: string | null;
    sources?: TrackSourceAvailability[] | null;
    // PL-04 full metadata tab: album/download/file details plus the sidecar
    // paths resolved by the backend against the real filesystem.
    album_artist?: string | null;
    label?: string | null;
    upc?: string | null;
    release_date?: string | null;
    total_tracks?: number | null;
    total_discs?: number | null;
    album_musicbrainz_id?: string | null;
    musicbrainz_release_id?: string | null;
    file_format?: string | null;
    file_size_bytes?: number | null;
    bit_depth?: number | null;
    sample_rate?: number | null;
    downloaded_at?: string | null;
    imported_from?: string | null;
    downloaded_from?: string | null;
    tempo_source?: string | null;
    tempo_confidence?: number | null;
    file_disambiguator?: string | null;
    animated_cover_path?: string | null;
    booklet_path?: string | null;
    hd_cover_path?: string | null;
}

function normalizeTrackMetadata(raw: unknown): TrackMetadataWithSources {
    // `TrackMetadata` en Rust lleva `#[serde(rename_all = "camelCase")]`
    // (trackId, artistName, filePath…). `pick` acepta ambas grafías para no
    // volver a romper ids/nombres si el backend cambia de convención: un id
    // perdido aquí se propaga a la persistencia, MPRIS y los listens.
    const optStr = (keys: string[]): string | null => {
        const value = pick<unknown>(raw, keys);
        return typeof value === 'string' ? value : null;
    };
    const optNum = (keys: string[]): number | null => {
        const value = pick<unknown>(raw, keys);
        return typeof value === 'number' && Number.isFinite(value) ? value : null;
    };
    const optBool = (keys: string[]): boolean | null => {
        const value = pick<unknown>(raw, keys);
        return typeof value === 'boolean' ? value : null;
    };
    const sources = pick<unknown>(raw, ['sources']);
    return {
        track_id: pickNumber(raw, ['track_id', 'trackId']),
        title: asString(pick<unknown>(raw, ['title'])),
        artist_name: optStr(['artist_name', 'artistName']),
        artist_id: optNum(['artist_id', 'artistId']),
        album_name: optStr(['album_name', 'albumName']),
        album_id: optNum(['album_id', 'albumId']),
        duration_ms: optNum(['duration_ms', 'durationMs']),
        track_number: optNum(['track_number', 'trackNumber']),
        disc_number: optNum(['disc_number', 'discNumber']),
        isrc: optStr(['isrc']),
        explicit: optBool(['explicit']),
        genre: optStr(['genre']),
        bpm: optNum(['bpm']),
        musical_key: optStr(['musical_key', 'musicalKey']),
        release_year: optNum(['release_year', 'releaseYear']),
        musicbrainz_id: optStr(['musicbrainz_id', 'musicbrainzId']),
        cover_art_url: optStr(['cover_art_url', 'coverArtUrl']),
        file_path: optStr(['file_path', 'filePath']),
        sources: Array.isArray(sources) ? (sources as TrackSourceAvailability[]) : null,
        album_artist: optStr(['album_artist', 'albumArtist']),
        label: optStr(['label']),
        upc: optStr(['upc']),
        release_date: optStr(['release_date', 'releaseDate']),
        total_tracks: optNum(['total_tracks', 'totalTracks']),
        total_discs: optNum(['total_discs', 'totalDiscs']),
        album_musicbrainz_id: optStr(['album_musicbrainz_id', 'albumMusicbrainzId']),
        musicbrainz_release_id: optStr(['musicbrainz_release_id', 'musicbrainzReleaseId']),
        file_format: optStr(['file_format', 'fileFormat']),
        file_size_bytes: optNum(['file_size_bytes', 'fileSizeBytes']),
        bit_depth: optNum(['bit_depth', 'bitDepth']),
        sample_rate: optNum(['sample_rate', 'sampleRate']),
        downloaded_at: optStr(['downloaded_at', 'downloadedAt']),
        imported_from: optStr(['imported_from', 'importedFrom']),
        downloaded_from: optStr(['downloaded_from', 'downloadedFrom']),
        tempo_source: optStr(['tempo_source', 'tempoSource']),
        tempo_confidence: optNum(['tempo_confidence', 'tempoConfidence']),
        file_disambiguator: optStr(['file_disambiguator', 'fileDisambiguator']),
        animated_cover_path: optStr(['animated_cover_path', 'animatedCoverPath']),
        booklet_path: optStr(['booklet_path', 'bookletPath']),
        hd_cover_path: optStr(['hd_cover_path', 'hdCoverPath']),
    };
}

/**
 * Fetch the stored metadata of a single track including its import sources.
 */
export async function getTrackMetadata(trackId: number): Promise<TrackMetadataWithSources> {
    const raw = await invokeCommand<unknown>('get_track_metadata', { trackId });
    return normalizeTrackMetadata(raw);
}

/**
 * Local path of the album's animated cover, downloaded or not. `null` when the
 * album has none or dynamic covers are off in Settings.
 */
export async function getPlaybackAnimatedCover(track: {
    id: number;
    artist: string;
    album?: string | null;
}): Promise<string | null> {
    const raw = await invokeCommand<unknown>('get_playback_animated_cover', {
        trackId: track.id > 0 ? track.id : null,
        artist: track.artist,
        album: track.album ?? '',
    });
    return typeof raw === 'string' && raw.length > 0 ? raw : null;
}

/**
 * The listen crediting (`record_local_play`) is no longer an IPC command
 * (P01, #132): the backend accumulates the 30 real seconds in its ticker and
 * credits once per session on its own — the UI never times playback.
 */

/**
 * Repair tracks missing their artist links (creates Unknown Artist entries
 * for orphan tracks). Returns the backend JSON report.
 */
export async function repairArtistLinks(): Promise<Record<string, unknown>> {
    const raw = await invokeCommand<unknown>('repair_artist_links');
    return asRecord(raw) ?? {};
}

/** Ghost-artists resolution report (matches Rust GhostArtistReport). */
export interface GhostArtistReport {
    duplicates_merged: number;
    musicbrainz_resolved: number;
    external_ids_linked: number;
    total_processed: number;
}

function countRecord(raw: unknown, keys: string[]): Record<string, number> {
    const rec = asRecord(raw) ?? {};
    const out: Record<string, number> = {};
    for (const k of keys) {
        const v = rec[k];
        out[k] = typeof v === 'number' && Number.isFinite(v) ? v : 0;
    }
    return out;
}

/**
 * Resolve ghost favorite artists (merge duplicates, link MusicBrainz/external ids).
 */
export async function resolveGhostArtists(): Promise<GhostArtistReport> {
    const raw = await invokeCommand<unknown>('resolve_ghost_artists');
    return countRecord(raw, ['duplicates_merged', 'musicbrainz_resolved', 'external_ids_linked', 'total_processed']) as unknown as GhostArtistReport;
}

/** Stub-album hydration report (matches Rust StubAlbumHydrationReport). */
export interface StubAlbumHydrationReport {
    duplicate_stubs_merged: number;
    albums_hydrated: number;
    tracks_inserted: number;
    total_processed: number;
}

/**
 * Hydrate stub favorite albums with tracklists from MusicBrainz or the library.
 */
export async function hydrateStubAlbums(): Promise<StubAlbumHydrationReport> {
    const raw = await invokeCommand<unknown>('hydrate_stub_albums');
    return countRecord(raw, ['duplicate_stubs_merged', 'albums_hydrated', 'tracks_inserted', 'total_processed']) as unknown as StubAlbumHydrationReport;
}

/**
 * L-75: rellena un solo álbum sin pistas («Refresh Album»). Si otro álbum con
 * el mismo UPC ya tiene pistas, `same_album_id` dice cuál abrir (no se fusiona
 * ni se borra nada).
 */
export async function hydrateStubAlbum(albumId: number): Promise<StubAlbumHydrationReport & { same_album_id: number | null }> {
    const raw = await invokeCommand<Record<string, unknown> | null>('hydrate_stub_album', { albumId });
    const counts = countRecord(raw, ['duplicate_stubs_merged', 'albums_hydrated', 'tracks_inserted', 'total_processed']) as unknown as StubAlbumHydrationReport;
    // Puede haber pistas nuevas aunque el contador no las cuente: siempre.
    invalidateLibraryPages('library-action');
    const same = raw?.same_album_id;
    return { ...counts, same_album_id: typeof same === 'number' ? same : null };
}

/** Album total_tracks recalculation report (TASK-138). */
export interface AlbumTotalTracksReconcileReport {
    updated_albums: number;
    divergent_before: number;
    divergent_after: number;
}

/**
 * Recalculate and reconcile albums.total_tracks against actual track counts.
 */
export async function recalculateAlbumTotalTracks(albumIds?: number[]): Promise<AlbumTotalTracksReconcileReport> {
    const raw = await invokeCommand<unknown>('recalculate_album_total_tracks', {
        albumIds: albumIds ?? null
    });
    const rec = asRecord(raw);
    const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0);
    return {
        updated_albums: num(rec?.updated_albums),
        divergent_before: num(rec?.divergent_before),
        divergent_after: num(rec?.divergent_after),
    };
}

/** Orphan empty albums purge report (TASK-70). */
export interface PurgeOrphanEmptyAlbumsReport {
    purged_albums_count: number;
    purged_album_artists_count: number;
    preserved_stubs_count: number;
}

/**
 * Purge empty orphan albums (0 tracks) and clean up orphan album_artists rows.
 */
export async function purgeOrphanEmptyAlbums(): Promise<PurgeOrphanEmptyAlbumsReport> {
    const raw = await invokeCommand<unknown>('purge_orphan_empty_albums');
    const rec = asRecord(raw);
    const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0);
    return {
        purged_albums_count: num(rec?.purged_albums_count),
        purged_album_artists_count: num(rec?.purged_album_artists_count),
        preserved_stubs_count: num(rec?.preserved_stubs_count),
    };
}

/** Storage reconciliation result (matches Rust StorageReconciliationResult). */
export interface StorageReconciliationResult {
    scanned_audio_files: number;
    relinked_downloads: number;
    purged_staging_files: number;
    ambiguous_files: string[];
    message: string;
}

/**
 * Reconcile orphan audio files on disk into `downloads` and purge .staging/*.part
 * residuals.
 */
export async function reconcileDownloadsFromStorage(musicDirOverride?: string): Promise<StorageReconciliationResult> {
    const raw = await invokeCommand<unknown>('reconcile_downloads_from_storage', {
        musicDirOverride: musicDirOverride ?? null
    });
    const rec = asRecord(raw);
    const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0);
    return {
        scanned_audio_files: num(rec?.scanned_audio_files),
        relinked_downloads: num(rec?.relinked_downloads),
        purged_staging_files: num(rec?.purged_staging_files),
        ambiguous_files: asArray<string>(rec?.ambiguous_files).filter((f): f is string => typeof f === 'string'),
        message: asString(rec?.message),
    };
}

// Export as namespace
export const libraryApi = {
    getLibrary,
    queryLibrary,
    queryLibraryCounts,
    queryLibraryAlbums,
    queryLibraryArtists,
    queryLibraryArtistTracks,
    getArtistTrackIds,
    getArtistQueueTracks,
    previewLibraryAction,
    runLibraryAction,
    previewLibraryMetadataEdit,
    runLibraryMetadataEdit,
    getFavoriteTracks,
    getFavoriteTrackIds,
    getFavoritesTracks,
    getFavoritesAlbums,
    getFavoritesArtists,
    syncFavorites,
    pushFavoriteToService,
    runIntegrityAudit,
    repairIntegrityIssues,
    reconcileLibraryPhysicalState,
    exportLibrary,
    importLibrary,
    searchLibrary,
    toggleAlbumFavorite,
    setFavorite,
    toggleArtistFavorite,
    getLibraryStats,
    searchTracks,
    getPlaylists,
    getPlaylistTracks,
    getPlaylistMissingDownloadTrackIds,
    getPlaylistQueueTracks,
    addToPlaylist,
    createPlaylist,
    reconcileQueue,
    normalizeQualityPreference,
    scanLocalLibrary,
    scanLocalLibraryWithProgress,
    syncLocalLibrary,
    getLocalTrackMetadata,
    removeTrack,
    stopLibraryWatcher,
    bulkRemoveTracks,
    toggleFavorite,
    toggleTrackFavorite,
    setTrackFavorite,
    showInFolder,
    getAlbum,
    getArtist,
    getTopArtists,
    getTopGenres,
    getAudioQualityDistribution,
    getTrackSourcesAvailability,
    checkTrackAvailability,
    checkTracksAvailability,
    getTrackMetadata,
    getPlaybackAnimatedCover,
    repairArtistLinks,
    resolveGhostArtists,
    hydrateStubAlbums,
    recalculateAlbumTotalTracks,
    purgeOrphanEmptyAlbums,
    reconcileDownloadsFromStorage,
    getTrackDetail,
    deleteTrackAudio,
    restoreTrackFromQuarantine,
};

// ==============================================
// TRACK DETAIL (L04, issue #101)
// ==============================================
// Panel lateral de detalle: UNA llamada IPC con el Track canónico, sus
// TrackSource por servicio, sus LibraryItem por cuenta y colección, la
// descarga y la evidencia de cuarentena (L09, #457). La faceta de duplicados
// sigue pendiente (#73): el backend la devuelve null y no se simula.

export interface TrackDetailSource {
    serviceId: number;
    serviceName: string;
    serviceTrackId: string | null;
    format: string | null;
    bitDepth: number | null;
    sampleRate: number | null;
    bitrate: number | null;
    qualityScore: number | null;
    available: boolean;
    availabilityStatus: string;
    availabilityReason: string | null;
    lastChecked: string | null;
}

export interface TrackDetailMembership {
    accountId: number;
    displayName: string | null;
    serviceName: string;
    collection: 'favorite' | 'playlist' | 'album' | 'artist' | 'purchase' | 'library';
    collectionId: number | null;
    collectionName: string | null;
    addedAt: string | null;
    /** #108: posición y fechas de la aparición de #77 que sostiene la playlist. */
    position: number | null;
    firstSeenAt: string | null;
    lastSeenAt: string | null;
    /** L09 (#457): esta pertenencia está en cuarentena. */
    quarantined: boolean;
}

export interface TrackDetailDownload {
    status: string;
    effectiveService: string | null;
    filePath: string | null;
    fileFormat: string | null;
    bitDepth: number | null;
    sampleRate: number | null;
    downloadedAt: string | null;
}

export interface TrackDetail {
    track: LibraryTrack;
    sources: TrackDetailSource[];
    memberships: TrackDetailMembership[];
    download: TrackDetailDownload | null;
    /** L09 (#457): causa de cuarentena más reciente, si la hay. */
    quarantine: TrackDetailQuarantine | null;
    /** `null` hasta #73/L10 (identidad ISRC∪huella). */
    duplicateGroup: null;
}

/** Error tipado del panel: una pista inexistente no es una fila vacía. */
export type TrackDetailError =
    | { kind: 'track_not_found'; trackId: number }
    | { kind: 'database'; message: string };

export interface DeleteTrackAudioResult {
    queueEntriesDeleted: number;
    downloadDeleted: boolean;
    audioFileDeleted: boolean;
}

/**
 * El comando devuelve el error tipado como objeto con `kind`; invokeCommand
 * envuelve lo que no es string/Error en TauriError con el original en
 * `details`. Normaliza ambos caminos al tipo discriminado.
 */
export function normalizeTrackDetailError(error: unknown): TrackDetailError {
    const raw: unknown = error !== null && typeof error === 'object' && 'kind' in error
        ? error
        : (error as { details?: unknown } | null | undefined)?.details;
    if (raw !== null && typeof raw === 'object' && (raw as Record<string, unknown>).kind === 'track_not_found') {
        return { kind: 'track_not_found', trackId: asNumber((raw as Record<string, unknown>).trackId) };
    }
    const message = formatActionError(error, 'Unknown error');
    return { kind: 'database', message };
}

function normalizeTrackDetailSource(item: unknown): TrackDetailSource {
    const rec = asRecord(item) ?? {};
    return {
        serviceId: asNumber(rec.serviceId ?? rec.service_id),
        serviceName: asString(rec.serviceName ?? rec.service_name, ''),
        serviceTrackId: (rec.serviceTrackId ?? rec.service_track_id) === undefined || (rec.serviceTrackId ?? rec.service_track_id) === null ? null : asString(rec.serviceTrackId ?? rec.service_track_id),
        format: rec.format === undefined || rec.format === null ? null : asString(rec.format),
        bitDepth: optionalNumber(rec.bitDepth ?? rec.bit_depth) ?? null,
        sampleRate: optionalNumber(rec.sampleRate ?? rec.sample_rate) ?? null,
        bitrate: optionalNumber(rec.bitrate) ?? null,
        qualityScore: optionalNumber(rec.qualityScore ?? rec.quality_score) ?? null,
        available: rec.available === true,
        availabilityStatus: asString(rec.availabilityStatus ?? rec.availability_status, 'unknown_unchecked'),
        availabilityReason: (rec.availabilityReason ?? rec.availability_reason) === undefined || (rec.availabilityReason ?? rec.availability_reason) === null ? null : asString(rec.availabilityReason ?? rec.availability_reason),
        lastChecked: (rec.lastChecked ?? rec.last_checked) === undefined || (rec.lastChecked ?? rec.last_checked) === null ? null : asString(rec.lastChecked ?? rec.last_checked),
    };
}

function normalizeTrackDetailMembership(item: unknown): TrackDetailMembership {
    const rec = asRecord(item) ?? {};
    const rawCollection = asString(rec.collection, 'favorite');
    const collections = ['favorite', 'playlist', 'album', 'artist', 'purchase', 'library'] as const;
    const collection = collections.find((value) => value === rawCollection) ?? 'favorite';
    return {
        accountId: asNumber(rec.accountId ?? rec.account_id),
        displayName: (rec.displayName ?? rec.display_name) === undefined || (rec.displayName ?? rec.display_name) === null ? null : asString(rec.displayName ?? rec.display_name),
        serviceName: asString(rec.serviceName ?? rec.service_name, ''),
        collection,
        collectionId: optionalNumber(rec.collectionId ?? rec.collection_id) ?? null,
        collectionName: (() => {
            const rawName = rec.collectionName ?? rec.collection_name;
            if (collection === 'playlist') {
                return displayPlaylistName(rawName === undefined || rawName === null ? null : asString(rawName));
            }
            return rawName === undefined || rawName === null ? null : asString(rawName);
        })(),
        addedAt: (rec.addedAt ?? rec.added_at) === undefined || (rec.addedAt ?? rec.added_at) === null ? null : asString(rec.addedAt ?? rec.added_at),
        position: optionalNumber(rec.position) ?? null,
        firstSeenAt: (rec.firstSeenAt ?? rec.first_seen_at) === undefined || (rec.firstSeenAt ?? rec.first_seen_at) === null ? null : asString(rec.firstSeenAt ?? rec.first_seen_at),
        lastSeenAt: (rec.lastSeenAt ?? rec.last_seen_at) === undefined || (rec.lastSeenAt ?? rec.last_seen_at) === null ? null : asString(rec.lastSeenAt ?? rec.last_seen_at),
        quarantined: rec.quarantined === true,
    };
}

function normalizeTrackDetailQuarantine(rec: unknown): TrackDetailQuarantine | null {
    const q = asRecord(rec);
    if (!q) return null;
    return {
        reason: asString(q.reason, 'membership_removed'),
        collection: asString(q.collection, 'favorite'),
        collectionId: optionalNumber(q.collectionId ?? q.collection_id) ?? null,
        accountId: optionalNumber(q.accountId ?? q.account_id) ?? null,
        serviceName: (q.serviceName ?? q.service_name) === undefined || (q.serviceName ?? q.service_name) === null ? null : asString(q.serviceName ?? q.service_name),
        collectionName: (() => {
            const rawName = q.collectionName ?? q.collection_name;
            if (asString(q.collection, 'favorite') === 'playlist') {
                return displayPlaylistName(rawName === undefined || rawName === null ? null : asString(rawName));
            }
            return rawName === undefined || rawName === null ? null : asString(rawName);
        })(),
        lastSeenAt: (q.lastSeenAt ?? q.last_seen_at) === undefined || (q.lastSeenAt ?? q.last_seen_at) === null ? null : asString(q.lastSeenAt ?? q.last_seen_at),
    };
}

function normalizeTrackDetailDownload(rec: unknown): TrackDetailDownload | null {
    const d = asRecord(rec);
    if (!d) return null;
    return {
        status: asString(d.status, 'not_downloaded'),
        effectiveService: (d.effectiveService ?? d.effective_service) === undefined || (d.effectiveService ?? d.effective_service) === null ? null : asString(d.effectiveService ?? d.effective_service),
        filePath: (d.filePath ?? d.file_path) === undefined || (d.filePath ?? d.file_path) === null ? null : asString(d.filePath ?? d.file_path),
        fileFormat: (d.fileFormat ?? d.file_format) === undefined || (d.fileFormat ?? d.file_format) === null ? null : asString(d.fileFormat ?? d.file_format),
        bitDepth: optionalNumber(d.bitDepth ?? d.bit_depth) ?? null,
        sampleRate: optionalNumber(d.sampleRate ?? d.sample_rate) ?? null,
        downloadedAt: (d.downloadedAt ?? d.downloaded_at) === undefined || (d.downloadedAt ?? d.downloaded_at) === null ? null : asString(d.downloadedAt ?? d.downloaded_at),
    };
}

/**
 * L04 (issue #101): detalle de pista en UNA llamada para el panel lateral.
 * El rechazo es un `TrackDetailError` tipado (`kind: 'track_not_found'`
 * para una pista inexistente).
 */
export async function getTrackDetail(trackId: number): Promise<TrackDetail> {
    try {
        const raw = asRecord(await invokeCommand<unknown>('get_library_track_detail', { trackId }));
        const page = normalizeLibraryPage({ tracks: raw?.track ? [raw.track] : [], total: raw?.track ? 1 : 0 }, 0, 1);
        if (!page.tracks[0]) {
            // El backend nunca responde con la faceta vacía para un id que
            // existe (es error tipado allí); por blindaje local, una
            // respuesta sin Track se rechaza igual.
            throw { kind: 'track_not_found', trackId } satisfies TrackDetailError;
        }
        return {
            track: page.tracks[0],
            sources: asArray(raw?.sources).map(normalizeTrackDetailSource),
            memberships: asArray(raw?.memberships).map(normalizeTrackDetailMembership),
            download: normalizeTrackDetailDownload(raw?.download),
            quarantine: normalizeTrackDetailQuarantine(raw?.quarantine),
            duplicateGroup: null,
        };
    } catch (error) {
        throw normalizeTrackDetailError(error);
    }
}

/**
 * L04 (issue #101): borrar el audio de una pista con confirmación previa en
 * la vista. Elimina solo el Download, sus entradas de cola y el fichero;
 * nunca el Track, sus TrackSource ni su pertenencia.
 */
export async function deleteTrackAudio(trackId: number): Promise<DeleteTrackAudioResult> {
    const raw = asRecord(await invokeCommand<unknown>('delete_track_audio', { trackId }));
    invalidateLibraryPages('download');
    return {
        queueEntriesDeleted: asNumber(raw?.queueEntriesDeleted ?? raw?.queue_entries_deleted),
        downloadDeleted: raw?.downloadDeleted === true || raw?.download_deleted === true,
        audioFileDeleted: raw?.audioFileDeleted === true || raw?.audio_file_deleted === true,
    };
}

/**
 * L09 (#457): restaura UNA pista desde cuarentena. La confirmación viaja al
 * servidor (`confirm: true`): sin ella no se toca ninguna marca. Solo borra
 * filas de `sync_quarantine`; el Track, sus TrackSource, sus pertenencias y
 * el audio sobreviven. No existe una acción de vaciado en bloque.
 */
export async function restoreTrackFromQuarantine(
    params: RestoreTrackQuarantineParams,
): Promise<RestoreTrackQuarantineResult> {
    const raw = asRecord(await invokeCommand<unknown>('restore_track_from_quarantine', {
        trackId: params.trackId,
        confirm: params.confirm,
    }));
    invalidateLibraryPages('quarantine');
    return {
        trackId: asNumber(raw?.trackId ?? raw?.track_id, params.trackId),
        membershipsRestored: asNumber(raw?.membershipsRestored ?? raw?.memberships_restored),
        playlistSourcesRestored: asNumber(raw?.playlistSourcesRestored ?? raw?.playlist_sources_restored),
    };
}






/** Pista de la lista completa de un álbum (álbum completo bajo pedido, 2026-12-25). */
export interface FullAlbumTrack {
    title: string
    artist: string | null
    durationMs: number | null
    trackNumber: number | null
    discNumber: number | null
    /** Pista propia; `null` si falta. */
    libraryTrackId: number | null
    /** Álbum (edición) de la biblioteca donde vive la pista propia. */
    libraryAlbumId: number | null
    libraryAlbumTitle: string | null
    /** `choice`: la versión que eligió el usuario para este hueco. */
    matchedBy: 'isrc' | 'title' | 'choice' | null
    service: string | null
    /** Id del servicio, para la reproducción efímera. */
    serviceId: number | null
    serviceTrackId: string | null
    isrc: string | null
    explicit: boolean | null
    /** Hueco de la lista, para guardar la versión elegida. */
    slotKey?: string
    /** Copias propias entre las que se puede cambiar. */
    versions?: TrackVersion[]
}

export interface TrackVersion {
    trackId: number
    albumTitle: string
    title: string
    explicit: boolean
    durationMs: number | null
    downloaded: boolean
}

export interface FullAlbumTracklist {
    albumId: number
    tracks: FullAlbumTrack[]
    service: string | null
    serviceAlbumId: string | null
    serviceAlbumTitle: string | null
    /** Motivo por el que no se pudo traer la lista (sin conexión, sin cuenta…). */
    error: string | null
    /** El servicio solo tiene la edición limpia de un álbum explícito. */
    cleanOnly?: boolean
}

/** Lista completa del álbum; el backend guarda 10 minutos la del servicio. */
export async function getFullAlbumTracklist(albumId: number, forceRefresh = false): Promise<FullAlbumTracklist> {
    return invokeCommand<FullAlbumTracklist>('get_full_album_tracklist', { albumId, forceRefresh })
}

export interface AddAlbumTracksReport {
    added: number
    skipped: number
    failed: { title: string; reason: string }[]
    /** Pista de la biblioteca de cada una añadida o que ya estaba. */
    tracks: { serviceTrackId: string; trackId: number }[]
}

/** Añade a la biblioteca pistas que faltan de la lista del álbum. */
export async function addMissingAlbumTracks(
    albumId: number,
    tracks: { service: string; serviceTrackId: string }[],
): Promise<AddAlbumTracksReport> {
    const report = await invokeCommand<AddAlbumTracksReport>('add_missing_album_tracks', { albumId, tracks })
    invalidateLibraryPages('library-action')
    return report
}

/** Lanzamiento del artista que el servicio tiene y la biblioteca no. */
export interface MissingRelease {
    title: string
    releaseYear: number | null
    trackCount: number | null
    coverUrl: string | null
    upc: string | null
    explicit: boolean | null
    service: string
    serviceAlbumId: string
}

export interface ArtistDiscography {
    artistId: number
    releases: MissingRelease[]
    error: string | null
    /** Un servicio tiene más resultados de los que se piden. */
    truncated: boolean
}

export async function getFullArtistDiscography(artistId: number, forceRefresh = false): Promise<ArtistDiscography> {
    return invokeCommand<ArtistDiscography>('get_full_artist_discography', { artistId, forceRefresh })
}

export async function addMissingArtistAlbum(
    artistId: number,
    service: string,
    serviceAlbumId: string,
): Promise<{ albumId: number; created: boolean }> {
    const report = await invokeCommand<{ albumId: number; created: boolean }>('add_missing_artist_album', {
        artistId,
        service,
        serviceAlbumId,
    })
    invalidateLibraryPages('library-action')
    return report
}

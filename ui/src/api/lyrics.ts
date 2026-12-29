/**
 * Lyrics API
 * 
 * Tauri commands for lyrics fetching and management.
 */

import { invokeCommand } from './tauri';
import { asArray, asNumber, asRecord, asString } from './normalize';
import type {
    BatchDeleteLyricsResult,
    BatchDeleteTrackError,
    BatchExportLyricsResult,
    BatchLyricsResult,
    LyricsCleanupTotals,
    Lyrics,
    LyricsSearchResult,
    LyricsVersion,
} from './types';

/**
 * Normalize a raw provider hit from `search_lyrics` into the documented wire
 * contract, tolerating missing/null fields.
 */
function normalizeSearchResult(raw: unknown): LyricsSearchResult {
    const rec = asRecord(raw) ?? {};
    return {
        source: asString(rec.source),
        title: asString(rec.title),
        artist: asString(rec.artist),
        album: typeof rec.album === 'string' ? rec.album : null,
        duration_ms: typeof rec.duration_ms === 'number' ? rec.duration_ms : null,
        synced_lyrics: typeof rec.synced_lyrics === 'string' ? rec.synced_lyrics : null,
        plain_lyrics: typeof rec.plain_lyrics === 'string' ? rec.plain_lyrics : null,
        sync_type: asString(rec.sync_type, 'NOT_SYNCED'),
        instrumental: rec.instrumental === true,
        ...(typeof rec.vocal_ttml === 'string' ? { vocal_ttml: rec.vocal_ttml } : {}),
    };
}

/**
 * Normalize batch-operation counters so missing fields default to 0, and read
 * the terminal `cancelled` flag the backend now sends instead of inferring it
 * from a progress event.
 */
function normalizeBatchResult(raw: unknown): BatchLyricsResult {
    const rec = asRecord(raw);
    return {
        fetched: asNumber(rec?.fetched),
        failed: asNumber(rec?.failed),
        skipped: asNumber(rec?.skipped),
        cancelled: rec?.cancelled === true,
        pruned: asNumber(rec?.pruned),
    };
}

// ==============================================
// LYRICS QUERIES
// ==============================================

/**
 * Get lyrics for a specific track
 */
export async function getLyrics(trackId: number): Promise<Lyrics | null> {
    return invokeCommand<Lyrics | null>('get_lyrics', { trackId });
}

/**
 * Normalize one persisted version of the listing. Source, language and format
 * are the values the backend stored; they are never invented here.
 */
function normalizeLyricsVersion(raw: unknown): LyricsVersion {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        track_id: asNumber(rec.track_id),
        provider_id: asString(rec.provider_id),
        source: asString(rec.source),
        language: typeof rec.language === 'string' && rec.language.length > 0 ? rec.language : null,
        format: asString(rec.format),
        sync_level: asString(rec.sync_level, 'none'),
        embedded_in_file: rec.embedded_in_file === true,
        obtained_at: typeof rec.obtained_at === 'string' ? rec.obtained_at : null,
        pinned: rec.pinned === true,
        pinned_at: typeof rec.pinned_at === 'string' ? rec.pinned_at : null,
        active: rec.active === true,
    };
}

function normalizeLyricsVersions(raw: unknown): LyricsVersion[] {
    return asArray<unknown>(raw).map(normalizeLyricsVersion);
}

/**
 * Get all lyrics (for batch processing)
 */
export async function getAllLyrics(options?: {
    limit?: number;
    offset?: number;
    format?: 'ttml' | 'lrc' | 'plain';
}): Promise<Lyrics[]> {
    const raw = await invokeCommand<unknown>('get_all_lyrics', options || {});
    return asArray<Lyrics>(raw);
}

/**
 * Persisted versions of one track: identity, pin and active state.
 */
export async function getLyricsVersions(trackId: number): Promise<LyricsVersion[]> {
    return normalizeLyricsVersions(await invokeCommand<unknown>('get_lyrics_versions', { trackId }));
}

/**
 * Pin one listed version. The backend returns the refreshed listing so the UI
 * badge reflects the persisted state immediately.
 */
export async function pinLyricsVersion(trackId: number, versionId: number): Promise<LyricsVersion[]> {
    return normalizeLyricsVersions(
        await invokeCommand<unknown>('pin_lyrics_version', { trackId, versionId }),
    );
}

/**
 * Remove the track pin. Without a pin the active version follows the rule.
 */
export async function unpinLyricsVersion(trackId: number): Promise<LyricsVersion[]> {
    return normalizeLyricsVersions(await invokeCommand<unknown>('unpin_lyrics_version', { trackId }));
}

/**
 * Search for lyrics online
 */
export async function searchLyrics(params: {
    title: string;
    artist: string;
    album?: string;
    durationMs?: number;
    /** Con la pista, las Fuentes que lo admiten buscan por su ISRC. */
    trackId?: number;
}): Promise<LyricsSearchResult[]> {
    const raw = await invokeCommand<unknown>('search_lyrics', params);
    return asArray<unknown>(raw).map(normalizeSearchResult);
}

// ==============================================
// LYRICS FETCHING
// ==============================================

/**
 * Fetch lyrics for a track from online sources and save to database
 */
export async function fetchLyrics(trackId: number): Promise<Lyrics | null> {
    return invokeCommand<Lyrics | null>('fetch_and_save_lyrics', { trackId });
}

/**
 * Batch fetch missing lyrics
 */
export async function batchFetchLyrics(trackIds: number[]): Promise<BatchLyricsResult> {
    return normalizeBatchResult(await invokeCommand<unknown>('batch_fetch_lyrics', { trackIds }));
}

/**
 * Batch fetch lyrics with real-time progress events
 * Listen to 'lyrics-fetch-progress' event for updates
 */
/**
 * `minSyncLevel` vale solo para esta corrida (PL-44): sin él manda el mínimo
 * de Settings > Lyrics, que el lote ya no reescribe.
 */
export async function batchFetchLyricsWithProgress(
    trackIds: number[],
    runId: number,
    minSyncLevel?: 'none' | 'line' | 'word' | 'syllable',
    options?: {
        syncedOnly?: boolean;
        upgradeUnsynced?: boolean;
    },
): Promise<BatchLyricsResult> {
    return normalizeBatchResult(
        await invokeCommand<unknown>('batch_fetch_lyrics_with_progress', {
            trackIds,
            runId,
            minSyncLevel: minSyncLevel ?? null,
            syncedOnly: options?.syncedOnly ?? false,
            upgradeUnsynced: options?.upgradeUnsynced ?? false,
        }),
    );
}

const batchRunIdBase = Date.now() * 1000 + 1;
let batchRunSeq = 0;

/**
 * Unique id for one batch run. The backend matches cancellations by id, so a
 * cancel requested while the dialog is up but before the command lands is
 * honoured by the run it names and can never abort a later one.
 */
export function newBatchRunId(): number {
    return batchRunIdBase + batchRunSeq++;
}

/**
 * Ask the run identified by `runId` to stop after the track in progress.
 */
export async function cancelBatchFetchLyrics(runId: number): Promise<boolean> {
    return invokeCommand<boolean>('cancel_batch_fetch_lyrics', { runId });
}

/**
 * Fetch all missing lyrics (auto-detect)
 */
export async function fetchMissingLyrics(limit?: number): Promise<BatchLyricsResult> {
    return normalizeBatchResult(await invokeCommand<unknown>('fetch_missing_lyrics', { limit }));
}

/**
 * Return all live track IDs missing active lyrics in a single query.
 */
export async function getMissingLyricsTrackIds(): Promise<number[]> {
    const raw = await invokeCommand<unknown>('get_missing_lyrics_track_ids');
    return asArray<number>(raw).filter((id): id is number => typeof id === 'number' && Number.isFinite(id));
}

// ==============================================
// LYRICS MANAGEMENT
// ==============================================

/**
 * Save/update lyrics for a track
 */
export async function saveLyrics(params: {
    trackId: number;
    format: 'ttml' | 'lrc' | 'plain';
    content: string;
    syncLevel?: 'syllable' | 'word' | 'line' | 'none';
    source?: string;
    language?: string;
    vocalTtml?: string | null;
}): Promise<Lyrics> {
    return invokeCommand<Lyrics>('save_lyrics', {
        params: {
            trackId: params.trackId,
            format: params.format,
            content: params.content,
            syncLevel: params.syncLevel,
            source: params.source,
            language: params.language,
            ...(params.vocalTtml ? { vocalTtml: params.vocalTtml } : {}),
        }
    });
}

/**
 * Delete lyrics for a track
 */
export async function deleteLyrics(trackId: number, format?: string): Promise<void> {
    return invokeCommand<void>('delete_lyrics', { trackId, format });
}

/**
 * Batch delete lyrics for multiple tracks in one backend transaction
 */
export async function batchDeleteLyrics(
    trackIds: number[],
    format?: string,
): Promise<BatchDeleteLyricsResult> {
    const raw = asRecord(await invokeCommand<unknown>('batch_delete_lyrics', {
        trackIds,
        format: format ?? null,
    }));
    const errors: BatchDeleteTrackError[] = asArray<unknown>(raw?.errors)
        .map((item) => {
            const rec = asRecord(item);
            return {
                track_id: asNumber(rec?.track_id),
                error: asString(rec?.error),
            };
        });
    return {
        deleted: asNumber(raw?.deleted),
        failed: asNumber(raw?.failed),
        errors,
    };
}

/**
 * Batch export lyrics for multiple tracks to a dialog-granted directory in one IPC call
 */
export async function batchExportLyrics(
    trackIds: number[],
    format: 'lrc' | 'txt' | 'ttml',
    directoryPath: string,
    grantToken?: string | null,
): Promise<BatchExportLyricsResult> {
    const raw = asRecord(await invokeCommand<unknown>('batch_export_lyrics', {
        trackIds,
        format,
        directoryPath,
        grantToken: grantToken ?? null,
    }));
    return {
        written: asNumber(raw?.written),
        skipped: asNumber(raw?.skipped),
        failed: asNumber(raw?.failed),
        errors: asArray<unknown>(raw?.errors)
            .filter((item): item is string => typeof item === 'string'),
    };
}

/**
 * S192: associate an external lyrics file (.lrc / .txt) with a track.
 * Format is detected server-side from content; persisted as source=manual_import.
 */
export async function importLyricsFile(
    trackId: number,
    filePath: string,
    grantToken?: string | null,
): Promise<Lyrics> {
    return invokeCommand<Lyrics>('import_lyrics_file', {
        trackId,
        filePath,
        grantToken: grantToken ?? null,
    });
}

/**
 * Embed lyrics into audio file
 */
export async function embedLyrics(trackId: number): Promise<boolean> {
    return invokeCommand<boolean>('embed_lyrics', { trackId });
}

/**
 * Batch embed lyrics into files
 */
export async function batchEmbedLyrics(trackIds: number[]): Promise<{
    embedded: number;
    failed: number;
    skipped: number;
}> {
    const raw = await invokeCommand<unknown>('batch_embed_lyrics', { trackIds });
    return {
        embedded: asNumber(asRecord(raw)?.embedded),
        failed: asNumber(asRecord(raw)?.failed),
        skipped: asNumber(asRecord(raw)?.skipped),
    };
}

/**
 * Clean stored lyrics offline (title lines, credits, HTML codes, impossible
 * times). Runs batch by batch until every track was checked; `onProgress` gets
 * the running totals.
 */
export async function cleanStoredLyrics(
    onProgress?: (totals: LyricsCleanupTotals) => void,
): Promise<LyricsCleanupTotals> {
    const totals: LyricsCleanupTotals = {
        checked: 0, cleaned: 0, files_updated: 0, kept_user: 0, kept_empty: 0, failed: 0,
    };
    let after = 0;
    for (;;) {
        const batch = asRecord(await invokeCommand<unknown>('clean_stored_lyrics', { after }));
        for (const key of Object.keys(totals) as (keyof LyricsCleanupTotals)[]) {
            totals[key] += asNumber(batch?.[key]);
        }
        onProgress?.({ ...totals });
        // The cursor only moves forward: anything else would loop forever.
        const next = asNumber(batch?.next_after);
        if (next <= after) return totals;
        after = next;
    }
}

// ==============================================
// LYRICS STATS
// ==============================================

/**
 * Get lyrics coverage statistics
 */
export async function getLyricsStats(): Promise<{
    total_tracks: number;
    with_lyrics: number;
    synced_lyrics: number;
    embedded_lyrics: number;
    syllable_tracks: number;
    word_tracks: number;
    line_tracks: number;
}> {
    const raw = await invokeCommand<unknown>('get_lyrics_stats');
    return {
        total_tracks: asNumber(asRecord(raw)?.total_tracks),
        with_lyrics: asNumber(asRecord(raw)?.with_lyrics),
        synced_lyrics: asNumber(asRecord(raw)?.synced_lyrics),
        embedded_lyrics: asNumber(asRecord(raw)?.embedded_lyrics),
        // PL-64: pistas por su Nivel más fino, contadas en el backend.
        syllable_tracks: asNumber(asRecord(raw)?.syllable_tracks),
        word_tracks: asNumber(asRecord(raw)?.word_tracks),
        line_tracks: asNumber(asRecord(raw)?.line_tracks),
    };
}

export interface LyricsQualityReport {
    invalid_timestamp_track_ids: number[];
    missing_timestamp_track_ids: number[];
    not_embedded_track_ids: number[];
}

function asNumberArray(raw: unknown): number[] {
    return asArray<unknown>(raw).filter(
        (value): value is number => typeof value === 'number' && Number.isFinite(value),
    );
}

/**
 * Compute library-wide lyrics quality issue track IDs in Rust without fetching
 * full lyric bodies over IPC.
 */
export async function getLyricsQualityReport(): Promise<LyricsQualityReport> {
    const raw = asRecord(await invokeCommand<unknown>('get_lyrics_quality_report'));
    return {
        invalid_timestamp_track_ids: asNumberArray(raw?.invalid_timestamp_track_ids),
        missing_timestamp_track_ids: asNumberArray(raw?.missing_timestamp_track_ids),
        not_embedded_track_ids: asNumberArray(raw?.not_embedded_track_ids),
    };
}


// ==============================================
// S200: LOCAL LYRICS HARVEST (embedded FLAC tags + sidecar files)
// ==============================================

/** One-shot probe: embedded FLAC lyrics or a sidecar next to the audio file. */
export async function probeTrackLyrics(trackId: number): Promise<Lyrics | null> {
    return invokeCommand<Lyrics | null>('probe_track_lyrics', { trackId });
}

export interface LyricsHarvestResult {
    scanned: number;
    sidecar_found: number;
    embedded_found: number;
    failed: number;
    /** #885: el usuario paró el barrido. */
    cancelled?: boolean;
}

/** Sweep every downloaded track with no lyrics and fill from disk. */
export async function harvestMissingLyrics(limit?: number): Promise<LyricsHarvestResult> {
    const raw = asRecord(await invokeCommand<unknown>('harvest_missing_lyrics', limit != null ? { limit } : {}));
    return {
        scanned: asNumber(raw?.scanned),
        sidecar_found: asNumber(raw?.sidecar_found),
        embedded_found: asNumber(raw?.embedded_found),
        failed: asNumber(raw?.failed),
    };
}

// ==============================================
// S202: LIBRARY-WIDE KARAOKE REFETCH + ANIMATED COVER SWEEP
// ==============================================

/** Honest counters from `refetch_karaoke_lyrics`. */
export interface KaraokeRefetchResult {
    checked: number;
    upgraded_to_word: number;
    upgraded_other: number;
    filled_from_missing: number;
    kept: number;
    downgraded_rejected: number;
    failed: number;
    embed_skipped: number;
    cancelled: boolean;
}

function normalizeKaraokeRefetch(raw: unknown): KaraokeRefetchResult {
    const rec = asRecord(raw);
    return {
        checked: asNumber(rec?.checked),
        upgraded_to_word: asNumber(rec?.upgraded_to_word),
        upgraded_other: asNumber(rec?.upgraded_other),
        filled_from_missing: asNumber(rec?.filled_from_missing),
        kept: asNumber(rec?.kept),
        downgraded_rejected: asNumber(rec?.downgraded_rejected),
        failed: asNumber(rec?.failed),
        embed_skipped: asNumber(rec?.embed_skipped),
        cancelled: rec?.cancelled === true,
    };
}

/**
 * Re-fetch lyrics for library tracks INCLUDING those that already have them,
 * aiming at karaoke/word-synced level. The backend never replaces a stored
 * word-synced lyric with a worse one (NO-DEGRADE).
 */
export async function refetchKaraokeLyrics(params?: {
    scope?: 'all' | 'downloaded';
    trackIds?: number[];
    limit?: number;
}): Promise<KaraokeRefetchResult> {
    const raw = await invokeCommand<unknown>('refetch_karaoke_lyrics', params ?? {});
    return normalizeKaraokeRefetch(raw);
}

export async function cancelKaraokeRefetch(): Promise<boolean> {
    return invokeCommand<boolean>('cancel_karaoke_refetch', {});
}

/** Honest counters from `sweep_animated_covers`. */
export interface AnimatedCoverSweepResult {
    scanned_albums: number;
    already_animated: number;
    downloaded: number;
    not_found: number;
    source_unavailable: number;
    failed: number;
    cancelled: boolean;
}

function normalizeCoverSweep(raw: unknown): AnimatedCoverSweepResult {
    const rec = asRecord(raw);
    return {
        scanned_albums: asNumber(rec?.scanned_albums),
        already_animated: asNumber(rec?.already_animated),
        downloaded: asNumber(rec?.downloaded),
        not_found: asNumber(rec?.not_found),
        source_unavailable: asNumber(rec?.source_unavailable),
        failed: asNumber(rec?.failed),
        cancelled: rec?.cancelled === true,
    };
}

/**
 * Sweep animated covers into existing album directories using the same storage
 * contract as the download pipeline (cover.webp sidecar + FLAC CoverFront).
 * Idempotent: albums with a valid animated cover.webp are skipped unless force.
 */
export async function sweepAnimatedCovers(params?: { force?: boolean; limit?: number }): Promise<AnimatedCoverSweepResult> {
    const raw = await invokeCommand<unknown>('sweep_animated_covers', params ?? {});
    return normalizeCoverSweep(raw);
}

export async function cancelAnimatedCoverSweep(): Promise<boolean> {
    return invokeCommand<boolean>('cancel_animated_cover_sweep', {});
}

// ==============================================
// SIDECAR MATERIALIZATION & DOMAIN RESOLUTION (IN-5: exposed capabilities)
// ==============================================

/** Result of materializing missing .lrc sidecars (TASK-111). */
export interface LrcMaterializationResult {
    scanned: number;
    materialized: number;
    already_present: number;
    missing_audio_file: number;
    failed: number;
    /** #885: el usuario paró el barrido. */
    cancelled?: boolean;
}

/**
 * Materialize missing .lrc sidecar files for downloaded tracks that have
 * lyrics stored in the database.
 */
export async function materializeMissingLrcSidecars(limit?: number): Promise<LrcMaterializationResult> {
    const raw = await invokeCommand<unknown>('materialize_missing_lrc_sidecars', { limit: limit ?? null });
    const rec = asRecord(raw);
    const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0);
    return {
        scanned: num(rec?.scanned),
        materialized: num(rec?.materialized),
        already_present: num(rec?.already_present),
        missing_audio_file: num(rec?.missing_audio_file),
        failed: num(rec?.failed),
        cancelled: rec?.cancelled === true,
    };
}

/** Result of materializing missing album covers (TASK-111). */
export interface CoverMaterializationResult {
    scanned_albums: number;
    already_present: number;
    materialized_from_embedded: number;
    materialized_from_url: number;
    missing_cover_url: number;
    failed: number;
    /** #885: el usuario paró el barrido. */
    cancelled?: boolean;
}

/** #885: pide parar un barrido de la biblioteca tras el elemento en curso. */
export async function cancelLibrarySweep(kind: 'lyrics' | 'covers' | 'lrc_sidecars'): Promise<void> {
    await invokeCommand<void>('cancel_library_sweep', { kind });
}

/**
 * Materialize missing album cover sidecars from embedded FLAC pictures or
 * the stored cover_art_url.
 */
export async function materializeMissingCovers(limit?: number): Promise<CoverMaterializationResult> {
    const raw = await invokeCommand<unknown>('materialize_missing_covers', { limit: limit ?? null });
    const rec = asRecord(raw);
    const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0);
    return {
        scanned_albums: num(rec?.scanned_albums),
        already_present: num(rec?.already_present),
        materialized_from_embedded: num(rec?.materialized_from_embedded),
        materialized_from_url: num(rec?.materialized_from_url),
        missing_cover_url: num(rec?.missing_cover_url),
        failed: num(rec?.failed),
    };
}

/** Parameters for the domain lyric resolver. */
export interface ResolveTrackLyricsParams {
    artist: string;
    title: string;
    album?: string | null;
    durationSec?: number | null;
    filePath?: string | null;
    trackId?: number | null;
    /** PL-43: salta la caché negativa de la pista y busca en las Fuentes. */
    force?: boolean;
}

/** Payload returned by the domain lyrics resolution orchestrator. */
export interface LyricsResolutionPayload {
    status: string;
    provider: string;
    strategy: string;
    [key: string]: unknown;
}

/**
 * Resolve lyrics via the domain contract orchestrator: with file_path it
 * verifies & embeds tags with mandatory re-read; with track_id it persists
 * the resolved lyrics into SQLite.
 */
export async function resolveTrackLyrics(params: ResolveTrackLyricsParams): Promise<LyricsResolutionPayload> {
    const raw = await invokeCommand<unknown>('resolve_track_lyrics', {
        artist: params.artist,
        title: params.title,
        album: params.album ?? null,
        durationSec: params.durationSec ?? null,
        filePath: params.filePath ?? null,
        trackId: params.trackId ?? null,
        ...(params.force ? { force: true } : {}),
    });
    const rec = asRecord(raw);
    return {
        status: asString(rec?.status),
        provider: asString(rec?.provider),
        strategy: asString(rec?.strategy),
        ...rec,
    };
}

// Export as namespace
export const lyricsApi = {
    getLyrics,
    getAllLyrics,
    getLyricsVersions,
    pinLyricsVersion,
    unpinLyricsVersion,
    searchLyrics,
    fetchLyrics,
    batchFetchLyrics,
    batchFetchLyricsWithProgress,
    newBatchRunId,
    cancelBatchFetchLyrics,
    fetchMissingLyrics,
    saveLyrics,
    importLyricsFile,
    deleteLyrics,
    batchDeleteLyrics,
    batchExportLyrics,
    embedLyrics,
    batchEmbedLyrics,
    cleanStoredLyrics,
    getLyricsStats,
    getLyricsQualityReport,
    probeTrackLyrics,
    harvestMissingLyrics,
    refetchKaraokeLyrics,
    cancelKaraokeRefetch,
    sweepAnimatedCovers,
    cancelAnimatedCoverSweep,
    materializeMissingLrcSidecars,
    materializeMissingCovers,
    cancelLibrarySweep,
    resolveTrackLyrics,
};

/**
 * Metadata API
 * 
 * Tauri commands for metadata enrichment and management.
 */

import { invokeCommand } from './tauri';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';
import { asArray, asNumber, asString, asRecord, pick, pickArray, pickNumber, optionalNumber, optionalString } from './normalize';
import type {
    LibraryTrack,
    MetadataMatch,
    MetadataStats,
    EnrichmentMode,
    EnrichmentJobSummary,
    EnrichmentPreview,
    CatalogIdentityAuditReport,
    CatalogAnomalyItem,
    CatalogRepairPlan,
    CatalogRepairPlanItem,
    CatalogRepairExecutionReport,
    DisambiguationRepairBaseline,
    DisambiguationRepairItem,
    DisambiguationRepairOutputHashes,
    DisambiguationRepairReport,
    UuidRenameItem,
    UuidRenameRevertReport,
    OperationRecoveryDetail,
    RecoveryAuditSummary,
    ConcurrencyStatsSummary,
    RepairHistoryRecord,
    DownloadRepairDryRunItem,
    TidalRepairApplyReport,
} from './types';
import {
    createConcurrencyGuard,
    createLatestAsyncCaller,
    createAsyncQueue,
    type ConcurrencyGuard,
    type ConcurrencyGuardOptions,
    type LatestAsyncCaller,
    type LatestAsyncResult,
} from './concurrency';
import {
    executeWithRecovery,
    isRetryableError,
    createOperationRecoveryTracker,
    type RetryOptions,
    type TrackedOperation,
    type OperationRecoveryState,
} from './resilience';

// ==============================================
// TYPES
// ==============================================

export interface TrackMetadata {
    id: number;
    title: string;
    artistName: string | null;
    albumName: string | null;
    trackNumber: number | null;
    discNumber: number | null;
    isrc: string | null;
    musicbrainzId: string | null;
    genre: string | null;
    releaseYear: number | null;
    bpm: number | null;
    musicalKey: string | null;
    explicit: boolean | null;
    durationMs: number | null;
    filePath: string | null;
}

export interface TrackTags {
    title: string;
    artist: string;
    album: string;
    album_artist?: string | null;
    composer?: string | null;
    genre?: string | null;
    style?: string | null;
    mood?: string | null;
    grouping?: string | null;
    language?: string | null;
    copyright?: string | null;
    label?: string | null;
    catalog_number?: string | null;
    isrc?: string | null;
    release_year?: string | null;
    comment?: string | null;
    track_number?: number | null;
    track_total?: number | null;
    disc_number?: number | null;
    disc_total?: number | null;
    bpm?: number | null;
    initial_key?: string | null;
    /** One `ARTIST` value each; without it the writer derives them from `artist`. */
    artists?: string[] | null;
}

export interface TrackTagsSnapshot {
    track_id: number;
    file_path: string;
    file_format: string;
    all_tags: Record<string, string[]>;
    has_cover: boolean;
    cover_mime?: string | null;
    has_animated_cover?: boolean;
    has_static_cover?: boolean;
    static_cover_mime?: string | null;
}

export interface TagVerification {
    file_exists: boolean;
    flac_valid: boolean;
    tags_match: boolean;
    cover_present: boolean;
    cover_size_bytes?: number | null;
    cover_mime?: string | null;
    cover_width?: number | null;
    cover_height?: number | null;
    lyrics_present: boolean;
    synced_lyrics_present: boolean;
    unsynced_lyrics_present: boolean;
    bpm_present: boolean;
    duration_sec?: number | null;
    mismatches?: Array<[string, string, string]>;
}

/**
 * Dry-run result of `plan_country_repair` (see
 * `crates/syncify-metadata-domain/src/country.rs`): what RELEASECOUNTRY /
 * RELEASEREGION should contain, computed by the same helpers the tag writers use.
 */
export interface CountryTagRepairPlan {
    original_country?: string | null;
    original_region?: string | null;
    target_country?: string | null;
    target_region?: string | null;
    needs_repair: boolean;
    reason?: string | null;
}

/** Report returned by `plan_country_tag_repair` (dry run) and `apply_country_tag_repair`. */
export interface CountryTagRepairReport {
    track_id: number;
    file_path: string;
    /** `false` for the dry run. */
    applied: boolean;
    needs_repair: boolean;
    plan: CountryTagRepairPlan;
    /** Tag values read back from the file after the repair (empty when dry run). */
    applied_tags: Record<string, string[]>;
    /** Values present on disk at planning time. */
    current_tags: Record<string, string[]>;
}

// ==============================================
// METADATA MANAGEMENT
// ==============================================

/**
 * Get overall metadata completeness statistics
 *
 * The Rust struct serializes camelCase (`totalTracks`, `withIsrc`, ...);
 * both spellings are accepted and normalized to the canonical snake_case contract.
 */
export async function getMetadataStats(): Promise<MetadataStats> {
    const raw = await invokeCommand<unknown>('get_metadata_stats');
    return {
        total_tracks: pickNumber(raw, ['total_tracks', 'totalTracks']),
        with_isrc: pickNumber(raw, ['with_isrc', 'withIsrc']),
        with_musicbrainz_id: pickNumber(raw, ['with_musicbrainz_id', 'withMusicbrainzId', 'withMusicBrainzId']),
        with_album: pickNumber(raw, ['with_album', 'withAlbum']),
        with_year: pickNumber(raw, ['with_year', 'withYear']),
        with_genre: pickNumber(raw, ['with_genre', 'withGenre']),
        with_art: pickNumber(raw, ['with_art', 'withArt']),
        average_completeness: pickNumber(raw, ['average_completeness', 'averageCompleteness']),
    };
}

/**
 * Get tracks that are missing core metadata
 */
export async function getTracksNeedingMetadata(limit: number = 100): Promise<LibraryTrack[]> {
    const raw = await invokeCommand<unknown>('get_tracks_needing_metadata', { limit });
    return asArray<LibraryTrack>(raw);
}

export type TrackMetadataUpdatePayload = Partial<{
    title: string;
    albumName: string;
    artistName: string;
    trackNumber: number;
    discNumber: number;
    isrc: string;
    explicit: boolean;
    genre: string;
    year: number;
    bpm: number;
    musicalKey: string;
    mbTrackId: string;
    label: string;
    subgenre: string;
    coverArtUrl: string;
    /** PL-18: campos que el usuario vació a propósito (se ponen a NULL). */
    clear: string[];
}>;

export interface BatchTrackMetadataUpdate {
    trackId: number;
    metadata: TrackMetadataUpdatePayload;
}

export interface BatchTrackMetadataError {
    trackId: number;
    error: string;
}

export interface BatchMetadataUpdateResult {
    updated: number;
    failed: number;
    errors: BatchTrackMetadataError[];
}

/**
 * Update metadata for a specific track
 */
export async function updateTrackMetadata(
    trackId: number,
    metadata: TrackMetadataUpdatePayload,
): Promise<LibraryTrack> {
    const updated = await invokeCommand<LibraryTrack>('update_track_metadata', {
        trackId,
        metadata
    });
    // L13 (#110): una edición de metadatos cambia la fila y los contadores.
    invalidateLibraryPages('metadata');
    return updated;
}

/**
 * Update metadata for multiple tracks in a single SQLite transaction.
 * Invalidates library pages at most once, only when at least one track updated.
 */
export async function batchUpdateTrackMetadata(
    items: BatchTrackMetadataUpdate[],
): Promise<BatchMetadataUpdateResult> {
    if (items.length === 0) {
        return { updated: 0, failed: 0, errors: [] };
    }
    const raw = await invokeCommand<unknown>('batch_update_track_metadata', {
        items,
    });
    const rec = asRecord(raw) ?? {};
    const errors = asArray<unknown>(pick(rec, ['errors'])).map((item) => {
        const errRec = asRecord(item) ?? {};
        return {
            trackId: pickNumber(errRec, ['trackId', 'track_id']),
            error: asString(pick(errRec, ['error']), ''),
        };
    });
    const updated = pickNumber(rec, ['updated']);
    const failed = pickNumber(rec, ['failed'], errors.length);
    if (updated > 0) {
        invalidateLibraryPages('metadata');
    }
    return { updated, failed, errors };
}

// ==============================================
// METADATA ENRICHMENT
// ==============================================

/**
 * Batch enrich metadata for multiple tracks
 */
export async function batchEnrichMetadata(trackIds: number[]): Promise<{
    enriched: number;
    failed: number;
    skipped: number;
}> {
    const raw = await invokeCommand<unknown>('batch_enrich_metadata', { tracks: trackIds });
    const payload = (raw && typeof raw === 'object' && 'data' in raw && (raw as { data: unknown }).data)
        ? (raw as { data: unknown }).data
        : raw;
    return {
        enriched: pickNumber(payload, ['enriched']),
        failed: pickNumber(payload, ['failed']),
        skipped: pickNumber(payload, ['skipped']),
    };
}

/**
 * Enrich all tracks needing metadata across the entire library.
 * Invokes native `start_library_enrichment` with mode 'incomplete_only'.
 */
export async function enrichAllNeeding(): Promise<{
    total: number;
    enriched: number;
    failed: number;
    jobSummary?: EnrichmentJobSummary;
}> {
    const raw = await invokeCommand<unknown>('start_library_enrichment', {
        mode: 'incomplete_only',
    });
    return {
        total: pickNumber(raw, ['totalTracks', 'total_tracks', 'total']),
        enriched: pickNumber(raw, ['modifiedTracks', 'modified_tracks', 'enriched']),
        failed: pickNumber(raw, ['failedTracks', 'failed_tracks', 'failed']),
        jobSummary: (raw && typeof raw === 'object' && ('jobId' in raw || 'job_id' in raw))
            ? (raw as EnrichmentJobSummary)
            : undefined,
    };
}

/**
 * Start incremental library enrichment with an explicit mode and optional track list.
 */
export async function startLibraryEnrichment(
    mode: EnrichmentMode = 'incomplete_only',
    trackIds?: number[]
): Promise<EnrichmentJobSummary> {
    return invokeCommand<EnrichmentJobSummary>('start_library_enrichment', {
        mode,
        trackIds,
    });
}

/**
 * Preview library enrichment to count eligible tracks before execution.
 */
export async function previewLibraryEnrichment(
    mode: EnrichmentMode = 'incomplete_only',
    trackIds?: number[]
): Promise<EnrichmentPreview> {
    return invokeCommand<EnrichmentPreview>('preview_library_enrichment', {
        mode,
        trackIds,
    });
}

/**
 * Cancel currently running library enrichment job.
 */
export async function cancelLibraryEnrichment(): Promise<boolean> {
    return invokeCommand<boolean>('cancel_library_enrichment');
}

/**
 * Query current status of background library enrichment job.
 */
export async function getLibraryEnrichmentStatus(): Promise<EnrichmentJobSummary | null> {
    return invokeCommand<EnrichmentJobSummary | null>('get_library_enrichment_status');
}

/**
 * Backfill album artwork via MusicBrainz ISRC → release-group → Cover Art Archive.
 * Only albums whose cover is currently empty are touched; every CAA URL is
 * HEAD-verified before being persisted.
 */
export async function fetchMissingCoverArt(limit: number = 100): Promise<{
    checked: number;
    updated: number;
    skipped: number;
    failed: number;
}> {
    const raw = await invokeCommand<unknown>('fetch_missing_cover_art', { limit });
    return {
        checked: pickNumber(raw, ['checked']),
        updated: pickNumber(raw, ['updated']),
        skipped: pickNumber(raw, ['skipped']),
        failed: pickNumber(raw, ['failed']),
    };
}

// ==============================================
// MUSICBRAINZ MATCHING
// ==============================================

/**
 * Match a track against MusicBrainz
 */
export async function matchMusicBrainz(params: {
    title: string;
    artist: string;
    album?: string;
    durationMs?: number;
    isrc?: string;
}): Promise<MetadataMatch[]> {
    const raw = await invokeCommand<unknown>('match_musicbrainz', { params });
    return asArray<MetadataMatch>(raw);
}

/**
 * Apply a MusicBrainz match to a track
 */
export async function applyMusicBrainzMatch(
    trackId: number,
    recordingId: string,
    options: { onlyIfMissing?: boolean } = {},
): Promise<boolean> {
    const applied = await invokeCommand<boolean>('apply_musicbrainz_match', {
        trackId,
        recordingId,
        ...options
    });
    invalidateLibraryPages('metadata');
    return applied;
}

/**
 * Auto-match tracks against MusicBrainz.
 *
 * Redirects the phantom `auto_match_musicbrainz` to canonical native commands:
 * - When specific `trackIds` are supplied: invokes `start_library_enrichment` with selection mode.
 * - Otherwise: triggers batch MusicBrainz lookup via `enrich_metadata_musicbrainz`.
 */
export async function autoMatchMusicBrainz(trackIds?: number[]): Promise<{
    matched: number;
    failed: number;
    noMatch: number;
}> {
    if (trackIds && trackIds.length > 0) {
        try {
            const raw = await invokeCommand<unknown>('start_library_enrichment', {
                mode: 'selection',
                trackIds,
            });
            const matched = pickNumber(raw, ['modifiedTracks', 'modified_tracks', 'matched']);
            const failed = pickNumber(raw, ['failedTracks', 'failed_tracks', 'failed']);
            const total = pickNumber(raw, ['totalTracks', 'total_tracks', 'total']) || trackIds.length;
            return {
                matched,
                failed,
                noMatch: Math.max(0, total - (matched + failed)),
            };
        } catch {
            // Fall back to batch ISRC lookup below if incremental worker cannot start
        }
    }

    const raw = await invokeCommand<unknown>('enrich_metadata_musicbrainz', {
        limit: trackIds && trackIds.length > 0 ? trackIds.length : undefined,
    });
    const total = pickNumber(raw, ['total', 'totalTracks']);
    const matched = pickNumber(raw, ['enriched', 'matched']);
    const failed = pickNumber(raw, ['failed']);
    return {
        matched,
        failed,
        noMatch: Math.max(0, total - (matched + failed)),
    };
}

/**
 * Batch enrich track metadata using MusicBrainz ISRC lookups.
 */
export async function enrichMetadataMusicBrainz(limit?: number): Promise<{
    total: number;
    enriched: number;
    failed: number;
}> {
    const raw = await invokeCommand<unknown>('enrich_metadata_musicbrainz', { limit });
    // L13 (#110): el enriquecimiento escribe metadatos en la biblioteca.
    invalidateLibraryPages('metadata');
    return {
        total: pickNumber(raw, ['total']),
        enriched: pickNumber(raw, ['enriched']),
        failed: pickNumber(raw, ['failed']),
    };
}

/**
 * Enrich tracks that lack a genre using Last.fm tags. The backend returns a
 * human-readable summary.
 */
export async function enrichGenreLastfm(): Promise<string> {
    const raw = await invokeCommand<unknown>('enrich_genre_lastfm');
    invalidateLibraryPages('metadata');
    return typeof raw === 'string' ? raw : '';
}

// ==============================================
// FINGERPRINTING
// ==============================================

/**
 * Check if fingerprinting is available
 */
export async function checkFingerprintAvailable(): Promise<boolean> {
    return invokeCommand<boolean>('check_fingerprint_available');
}

/**
 * A single AcoustID fingerprint match.
 *
 * Contract owner: `scripts/fingerprint_bridge.py` (`identify` command) emits
 * `{"success": true, "data": {"matches": [ ... ]}}`; these keys mirror the
 * per-match dict built there. Do not read `data.recordings` — that key does not
 * exist in the bridge payload.
 */
export interface AcoustIDMatch {
    acoustid: string;
    acoustid_id: string | null;
    score: number;
    recording_id: string | null;
    title: string | null;
    artist: string | null;
    album: string | null;
    duration: number | null;
    musicbrainz_artistid: string | null;
}

function normalizeAcoustIDMatch(raw: unknown): AcoustIDMatch {
    return {
        acoustid: asString(pick(raw, ['acoustid'])),
        acoustid_id: optionalString(pick(raw, ['acoustid_id', 'acoustidId'])),
        score: pickNumber(raw, ['score']),
        recording_id: optionalString(pick(raw, ['recording_id', 'recordingId'])),
        title: optionalString(pick(raw, ['title'])),
        artist: optionalString(pick(raw, ['artist'])),
        album: optionalString(pick(raw, ['album'])),
        duration: optionalNumber(pick(raw, ['duration'])) ?? null,
        musicbrainz_artistid: optionalString(
            pick(raw, ['musicbrainz_artistid', 'musicbrainzArtistId', 'musicbrainz_artist_id'])
        ),
    };
}

/**
 * Identify audio by fingerprint (AcoustID).
 *
 * Returns the ranked matches from `data.matches`; a failed or malformed
 * response yields an empty array instead of throwing.
 */
export async function identifyAudio(filePath: string): Promise<AcoustIDMatch[]> {
    const raw = await invokeCommand<unknown>('identify_audio', { filePath });
    return pickArray<unknown>(pick(raw, ['data']), ['matches']).map(normalizeAcoustIDMatch);
}

export interface BatchIdentifyAudioItem {
    index: number;
    filePath: string;
    success: boolean;
    matches: AcoustIDMatch[];
    error: string | null;
}

export interface BatchIdentifyAudioResult {
    batchId: string;
    total: number;
    identified: number;
    failed: number;
    results: BatchIdentifyAudioItem[];
}

/**
 * Batch identify multiple audio files via a single streaming AcoustID worker.
 */
export async function batchIdentifyAudio(filePaths: string[]): Promise<BatchIdentifyAudioResult> {
    const raw = await invokeCommand<unknown>('batch_identify_audio', { filePaths });
    const payload = pick(raw, ['data']) ?? raw;
    const rawResults = pickArray<unknown>(payload, ['results']);
    const results: BatchIdentifyAudioItem[] = rawResults.map((item, fallbackIndex) => {
        const directMatches = pickArray<unknown>(item, ['matches']);
        const nestedMatches = pickArray<unknown>(pick(item, ['data']), ['matches']);
        const rawMatches = directMatches.length > 0 ? directMatches : nestedMatches;
        return {
            index: optionalNumber(pick(item, ['index'])) ?? fallbackIndex,
            filePath: asString(pick(item, ['file_path', 'filePath']), filePaths[fallbackIndex] ?? ''),
            success: Boolean(pick(item, ['success'])),
            matches: rawMatches.map(normalizeAcoustIDMatch),
            error: optionalString(pick(item, ['error'])),
        };
    });

    return {
        batchId: asString(pick(payload, ['batch_id', 'batchId'])),
        total: pickNumber(payload, ['total'], filePaths.length),
        identified: pickNumber(payload, ['identified'], 0),
        failed: pickNumber(payload, ['failed'], 0),
        results,
    };
}

/**
 * Find duplicate audio files
 */
export async function findAudioDuplicates(): Promise<{
    groups: Array<{ fingerprint: string; tracks: LibraryTrack[] }>;
    totalDuplicates: number;
}> {
    const raw = await invokeCommand<unknown>('find_audio_duplicates');
    return {
        groups: asArray<{ fingerprint: string; tracks: LibraryTrack[] }>(pick(raw, ['groups'])),
        totalDuplicates: pickNumber(raw, ['totalDuplicates', 'total_duplicates']),
    };
}

// ==============================================
// METADATA EDITING & TAGS IPC
// ==============================================

/**
 * Write edited tags directly to audio file (FLAC Vorbis comments).
 * Delegates to native `write_track_tags` command and returns a roundtrip TagVerification report.
 */
export async function writeTrackTags(trackId: number, tags: TrackTags): Promise<TagVerification> {
    return invokeCommand<TagVerification>('write_track_tags', {
        trackId,
        tags,
        metadata: tags,
    });
}

/**
 * Read raw tag snapshot directly from local audio file.
 * Returns a TrackTagsSnapshot containing all tags, file format, and cover art info.
 */
export async function readTrackTags(trackId: number): Promise<TrackTagsSnapshot> {
    return invokeCommand<TrackTagsSnapshot>('read_track_tags', { trackId });
}

/**
 * Dry run of the country/region tag repair (FLAC only): reports what
 * RELEASECOUNTRY / COUNTRY / RELEASEREGION would become without touching the file.
 * Delegates to native `plan_country_tag_repair`.
 */
export async function planCountryTagRepair(trackId: number): Promise<CountryTagRepairReport> {
    return invokeCommand<CountryTagRepairReport>('plan_country_tag_repair', { trackId });
}

/**
 * Applies the country/region tag repair to the file on disk and re-reads it to
 * verify every tag landed. Delegates to native `apply_country_tag_repair`.
 */
export async function applyCountryTagRepair(trackId: number): Promise<CountryTagRepairReport> {
    return invokeCommand<CountryTagRepairReport>('apply_country_tag_repair', { trackId });
}

/**
 * S158: Compute rich dry-run repair audit items for corrupt Tidal downloads (read-only)
 */
export async function getTidalRepairDryRun(): Promise<DownloadRepairDryRunItem[]> {
    const raw = await invokeCommand<unknown>('get_tidal_repair_dry_run');
    return asArray<DownloadRepairDryRunItem>(raw);
}

/**
 * Apply a confirmed Tidal metadata & path repair plan with baseline verification
 * and per-item rollback safety.
 */
export async function applyTidalRepairPlan(
    plan: DownloadRepairDryRunItem[],
    confirmed: boolean,
): Promise<TidalRepairApplyReport> {
    const raw = await invokeCommand<unknown>('apply_tidal_repair_plan', {
        plan,
        confirmed,
    });
    const rec = asRecord(raw) ?? {};
    const results = asArray<unknown>(pick(rec, ['results'])).map((item) => {
        const itemRec = asRecord(item) ?? {};
        return {
            download_id: pickNumber(itemRec, ['download_id', 'downloadId']),
            title: asString(pick(itemRec, ['title']), ''),
            success: Boolean(pick(itemRec, ['success'])),
            old_path: asString(pick(itemRec, ['old_path', 'oldPath']), ''),
            new_path: asString(pick(itemRec, ['new_path', 'newPath']), ''),
            moved: Boolean(pick(itemRec, ['moved'])),
            tags_applied: Boolean(pick(itemRec, ['tags_applied', 'tagsApplied'])),
            error: optionalString(pick(itemRec, ['error'])),
        };
    });
    const errors = asArray<string>(pick(rec, ['errors'])).map((e) => asString(e, '')).filter(Boolean);
    const total = pickNumber(rec, ['total'], results.length);
    const applied = pickNumber(rec, ['applied']);
    const failed = pickNumber(rec, ['failed'], errors.length);
    if (applied > 0) {
        invalidateLibraryPages('metadata');
    }
    return { total, applied, failed, results, errors };
}

/**
 * S163: Query persistent, append-only historical audit records of applied repairs (read-only)
 */
export async function getRepairHistory(limit: number = 100, offset: number = 0): Promise<RepairHistoryRecord[]> {
    const safeLimit = Math.max(0, limit);
    const safeOffset = Math.max(0, offset);
    const raw = await invokeCommand<unknown>('get_repair_history', { limit: safeLimit, offset: safeOffset });
    return asArray<RepairHistoryRecord>(raw).map((record) => {
        const rec = asRecord(record);
        return {
            id: pickNumber(rec, ['id']),
            repair_id: asString(pick(rec, ['repair_id', 'repairId']), ''),
            timestamp: asString(pick(rec, ['timestamp']), ''),
            download_id: typeof pick(rec, ['download_id', 'downloadId']) === 'number'
                ? (pick(rec, ['download_id', 'downloadId']) as number)
                : null,
            old_track_id: typeof pick(rec, ['old_track_id', 'oldTrackId']) === 'number'
                ? (pick(rec, ['old_track_id', 'oldTrackId']) as number)
                : null,
            new_track_id: typeof pick(rec, ['new_track_id', 'newTrackId']) === 'number'
                ? (pick(rec, ['new_track_id', 'newTrackId']) as number)
                : null,
            old_path: asString(pick(rec, ['old_path', 'oldPath']), ''),
            new_path: asString(pick(rec, ['new_path', 'newPath']), ''),
            input_file_hash: asString(pick(rec, ['input_file_hash', 'inputFileHash']), ''),
            output_file_hash: pick(rec, ['output_file_hash', 'outputFileHash'])
                ? asString(pick(rec, ['output_file_hash', 'outputFileHash']))
                : null,
            audio_payload_hash_before: pick(rec, ['audio_payload_hash_before', 'audioPayloadHashBefore'])
                ? asString(pick(rec, ['audio_payload_hash_before', 'audioPayloadHashBefore']))
                : null,
            audio_payload_hash_after: pick(rec, ['audio_payload_hash_after', 'audioPayloadHashAfter'])
                ? asString(pick(rec, ['audio_payload_hash_after', 'audioPayloadHashAfter']))
                : null,
            baseline_validation: asString(pick(rec, ['baseline_validation', 'baselineValidation']), 'Valid'),
            actions: asArray<string>(pick(rec, ['actions'])),
            rollback_state: pick(rec, ['rollback_state', 'rollbackState'])
                ? asString(pick(rec, ['rollback_state', 'rollbackState']))
                : null,
            provenance: asString(pick(rec, ['provenance']), 'CatalogIdentityRepair'),
            result: asString(pick(rec, ['result']), 'success'),
            details_json: pick(rec, ['details_json', 'detailsJson'])
                ? asString(pick(rec, ['details_json', 'detailsJson']))
                : null,
        };
    });
}

/**
 * Normalizes a single catalog anomaly item from backend payloads
 */
export function normalizeCatalogAnomalyItem(raw: unknown): CatalogAnomalyItem {
    const rec = asRecord(raw);
    const category = asString(pick(rec, ['category', 'anomaly_category', 'anomalyCategory']), 'UnknownAnomaly');
    const entity_type = asString(pick(rec, ['entity_type', 'entityType']), 'unknown');
    const entity_id = typeof pick(rec, ['entity_id', 'entityId']) === 'number'
        ? (pick(rec, ['entity_id', 'entityId']) as number)
        : null;
    const service_id = typeof pick(rec, ['service_id', 'serviceId']) === 'number'
        ? (pick(rec, ['service_id', 'serviceId']) as number)
        : null;
    const service_track_id = pick(rec, ['service_track_id', 'serviceTrackId'])
        ? asString(pick(rec, ['service_track_id', 'serviceTrackId']))
        : null;
    const message = asString(pick(rec, ['message', 'current_state', 'currentState']), '');
    const suggested_action = asString(
        pick(rec, ['suggested_action', 'suggestedAction', 'proposed_state', 'proposedState']),
        ''
    );

    return {
        category,
        entity_type,
        entity_id,
        service_id,
        service_track_id,
        message,
        suggested_action,
    };
}

/**
 * Normalizes a catalog identity audit report
 */
export function normalizeCatalogAuditReport(raw: unknown): CatalogIdentityAuditReport {
    const rec = asRecord(raw);
    const rawDetails = pick(rec, ['details']);
    const details = asArray(rawDetails)
        .map(normalizeCatalogAnomalyItem)
        .filter((d) => d.category !== '');

    const duplicate_service_sources_count = pickNumber(rec, ['duplicate_service_sources_count', 'duplicateServiceSourcesCount']);
    const conflicting_isrc_count = pickNumber(rec, ['conflicting_isrc_count', 'conflictingIsrcCount']);
    const ghost_tracks_count = pickNumber(rec, ['ghost_tracks_count', 'ghostTracksCount']);
    const ghost_albums_count = pickNumber(rec, ['ghost_albums_count', 'ghostAlbumsCount']);
    const ghost_artists_count = pickNumber(rec, ['ghost_artists_count', 'ghostArtistsCount']);
    const downloads_without_canonical_track_count = pickNumber(rec, ['downloads_without_canonical_track_count', 'downloadsWithoutCanonicalTrackCount']);
    const canonical_tracks_without_valid_source_count = pickNumber(rec, ['canonical_tracks_without_valid_source_count', 'canonicalTracksWithoutValidSourceCount']);
    const placeholder_metadata_count = pickNumber(rec, ['placeholder_metadata_count', 'placeholderMetadataCount']);
    const ambiguous_editions_count = pickNumber(rec, ['ambiguous_editions_count', 'ambiguousEditionsCount']);
    const orphan_playlist_links_count = pickNumber(rec, ['orphan_playlist_links_count', 'orphanPlaylistLinksCount']);
    const physical_path_mismatches_count = pickNumber(rec, ['physical_path_mismatches_count', 'physicalPathMismatchesCount']);
    const metadata_provenance_conflicts_count = pickNumber(rec, ['metadata_provenance_conflicts_count', 'metadataProvenanceConflictsCount']);
    const invalid_filenames_count = pickNumber(rec, ['invalid_filenames_count', 'invalidFilenamesCount']);
    const invalid_taggings_count = pickNumber(rec, ['invalid_taggings_count', 'invalidTaggingsCount']);
    const sidecar_mismatches_count = pickNumber(rec, ['sidecar_mismatches_count', 'sidecarMismatchesCount']);
    const staging_residuals_count = pickNumber(rec, ['staging_residuals_count', 'stagingResidualsCount']);

    const sumCounters = duplicate_service_sources_count +
        conflicting_isrc_count +
        ghost_tracks_count +
        ghost_albums_count +
        ghost_artists_count +
        downloads_without_canonical_track_count +
        canonical_tracks_without_valid_source_count +
        placeholder_metadata_count +
        ambiguous_editions_count +
        orphan_playlist_links_count +
        physical_path_mismatches_count +
        metadata_provenance_conflicts_count +
        invalid_filenames_count +
        invalid_taggings_count +
        sidecar_mismatches_count +
        staging_residuals_count;

    const total_anomalies = pickNumber(rec, ['total_anomalies', 'totalAnomalies'], sumCounters || details.length);

    return {
        audit_timestamp: asString(pick(rec, ['audit_timestamp', 'auditTimestamp']), new Date().toISOString()),
        duplicate_service_sources_count,
        conflicting_isrc_count,
        ghost_tracks_count,
        ghost_albums_count,
        ghost_artists_count,
        downloads_without_canonical_track_count,
        canonical_tracks_without_valid_source_count,
        placeholder_metadata_count,
        ambiguous_editions_count,
        orphan_playlist_links_count,
        physical_path_mismatches_count,
        metadata_provenance_conflicts_count,
        invalid_filenames_count,
        invalid_taggings_count,
        sidecar_mismatches_count,
        staging_residuals_count,
        total_anomalies,
        details,
    };
}

/**
 * S165: Read-only forensic audit across 16 categories of catalog consistency
 */
export async function auditCatalogIdentity(): Promise<CatalogIdentityAuditReport> {
    const raw = await invokeCommand<unknown>('audit_catalog_identity');
    return normalizeCatalogAuditReport(raw);
}

/**
 * Normalizes catalog repair plan items
 */
export function normalizeRepairPlanItem(raw: unknown): CatalogRepairPlanItem {
    const rec = asRecord(raw);
    return {
        anomaly_category: asString(pick(rec, ['anomaly_category', 'anomalyCategory', 'category']), 'UnknownAnomaly'),
        entity_type: asString(pick(rec, ['entity_type', 'entityType']), 'unknown'),
        entity_id: typeof pick(rec, ['entity_id', 'entityId']) === 'number'
            ? (pick(rec, ['entity_id', 'entityId']) as number)
            : null,
        current_state: asString(pick(rec, ['current_state', 'currentState']), ''),
        proposed_state: asString(pick(rec, ['proposed_state', 'proposedState']), ''),
        requires_fs_mutation: pick(rec, ['requires_fs_mutation', 'requiresFsMutation']) === true,
        file_path: pick(rec, ['file_path', 'filePath']) ? asString(pick(rec, ['file_path', 'filePath'])) : null,
    };
}

/**
 * Normalizes catalog repair plan
 */
export function normalizeCatalogRepairPlan(raw: unknown): CatalogRepairPlan {
    const rec = asRecord(raw);
    return {
        plan_id: asString(pick(rec, ['plan_id', 'planId']), ''),
        created_at: asString(pick(rec, ['created_at', 'createdAt']), new Date().toISOString()),
        items_to_repair: asArray(pick(rec, ['items_to_repair', 'itemsToRepair'])).map(normalizeRepairPlanItem),
        requires_confirmation: pick(rec, ['requires_confirmation', 'requiresConfirmation']) !== false,
    };
}

/**
 * S165: Generate a non-mutating Dry-Run plan for catalog identity repair
 */
export async function planCatalogIdentityRepair(): Promise<CatalogRepairPlan> {
    const raw = await invokeCommand<unknown>('plan_catalog_identity_repair');
    return normalizeCatalogRepairPlan(raw);
}

/**
 * Normalizes catalog repair execution report
 */
export function normalizeCatalogRepairExecutionReport(raw: unknown, fallbackPlanId: string = ''): CatalogRepairExecutionReport {
    const rec = asRecord(raw);
    return {
        plan_id: asString(pick(rec, ['plan_id', 'planId']), fallbackPlanId),
        executed_at: asString(pick(rec, ['executed_at', 'executedAt']), new Date().toISOString()),
        items_attempted: pickNumber(rec, ['items_attempted', 'itemsAttempted']),
        items_succeeded: pickNumber(rec, ['items_succeeded', 'itemsSucceeded']),
        items_failed: pickNumber(rec, ['items_failed', 'itemsFailed']),
        db_backup_path: pick(rec, ['db_backup_path', 'dbBackupPath']) ? asString(pick(rec, ['db_backup_path', 'dbBackupPath'])) : null,
        db_backup_sha256: pick(rec, ['db_backup_sha256', 'dbBackupSha256']) ? asString(pick(rec, ['db_backup_sha256', 'dbBackupSha256'])) : null,
        errors: pickArray<string>(rec, ['errors']),
    };
}

/**
 * S165: Apply catalog repair plan with explicit confirmation, SHA-256 backup, and append-only audit trail
 */
export async function applyCatalogIdentityRepair(
    plan: CatalogRepairPlan,
    confirmed: boolean
): Promise<CatalogRepairExecutionReport> {
    if (confirmed !== true) {
        throw new Error('applyCatalogIdentityRepair: execution requires explicit confirmation (confirmed: true)');
    }
    if (!plan || typeof plan !== 'object' || !plan.plan_id || typeof plan.plan_id !== 'string' || plan.plan_id.trim() === '') {
        throw new Error('applyCatalogIdentityRepair: invalid repair plan, non-empty plan_id is required');
    }

    const raw = await invokeCommand<unknown>('apply_catalog_identity_repair', { plan, confirmed });
    return normalizeCatalogRepairExecutionReport(raw, plan.plan_id);
}

/**
 * Normalizes a repair baseline snapshot (file, audio payload, and sidecar LRC hashes)
 */
export function normalizeDisambiguationRepairBaseline(raw: unknown): DisambiguationRepairBaseline | null {
    const rec = asRecord(raw);
    if (!rec) return null;
    return {
        file_path: asString(pick(rec, ['file_path', 'filePath']), ''),
        input_sha256: asString(pick(rec, ['input_sha256', 'inputSha256']), ''),
        input_size: pickNumber(rec, ['input_size', 'inputSize']),
        input_modified_at: pickNumber(rec, ['input_modified_at', 'inputModifiedAt']),
        audio_content_hash: pick(rec, ['audio_content_hash', 'audioContentHash']) ? asString(pick(rec, ['audio_content_hash', 'audioContentHash'])) : null,
        lrc_path: pick(rec, ['lrc_path', 'lrcPath']) ? asString(pick(rec, ['lrc_path', 'lrcPath'])) : null,
        lrc_sha256: pick(rec, ['lrc_sha256', 'lrcSha256']) ? asString(pick(rec, ['lrc_sha256', 'lrcSha256'])) : null,
        lrc_size: pick(rec, ['lrc_size', 'lrcSize']) ? pickNumber(rec, ['lrc_size', 'lrcSize']) : null,
        lrc_modified_at: pick(rec, ['lrc_modified_at', 'lrcModifiedAt']) ? pickNumber(rec, ['lrc_modified_at', 'lrcModifiedAt']) : null,
    };
}

/**
 * Normalizes the before/after hash audit captured around an applied rename
 */
export function normalizeDisambiguationRepairOutputHashes(raw: unknown): DisambiguationRepairOutputHashes | null {
    const rec = asRecord(raw);
    if (!rec) return null;
    return {
        file_hash_before: asString(pick(rec, ['file_hash_before', 'fileHashBefore']), ''),
        file_hash_after: pick(rec, ['file_hash_after', 'fileHashAfter']) ? asString(pick(rec, ['file_hash_after', 'fileHashAfter'])) : null,
        audio_content_hash_before: pick(rec, ['audio_content_hash_before', 'audioContentHashBefore']) ? asString(pick(rec, ['audio_content_hash_before', 'audioContentHashBefore'])) : null,
        audio_content_hash_after: pick(rec, ['audio_content_hash_after', 'audioContentHashAfter']) ? asString(pick(rec, ['audio_content_hash_after', 'audioContentHashAfter'])) : null,
        lrc_hash_before: pick(rec, ['lrc_hash_before', 'lrcHashBefore']) ? asString(pick(rec, ['lrc_hash_before', 'lrcHashBefore'])) : null,
        lrc_hash_after: pick(rec, ['lrc_hash_after', 'lrcHashAfter']) ? asString(pick(rec, ['lrc_hash_after', 'lrcHashAfter'])) : null,
    };
}

/**
 * Normalizes a single disambiguation repair candidate
 */
export function normalizeDisambiguationRepairItem(raw: unknown): DisambiguationRepairItem {
    const rec = asRecord(raw);
    return {
        track_id: pickNumber(rec, ['track_id', 'trackId']),
        isrc: pick(rec, ['isrc']) ? asString(pick(rec, ['isrc'])) : null,
        current_audio_path: asString(pick(rec, ['current_audio_path', 'currentAudioPath']), ''),
        target_audio_path: asString(pick(rec, ['target_audio_path', 'targetAudioPath']), ''),
        current_lrc_path: pick(rec, ['current_lrc_path', 'currentLrcPath']) ? asString(pick(rec, ['current_lrc_path', 'currentLrcPath'])) : null,
        target_lrc_path: pick(rec, ['target_lrc_path', 'targetLrcPath']) ? asString(pick(rec, ['target_lrc_path', 'targetLrcPath'])) : null,
        source_title: asString(pick(rec, ['source_title', 'sourceTitle']), ''),
        display_title: asString(pick(rec, ['display_title', 'displayTitle']), ''),
        file_disambiguator: asString(pick(rec, ['file_disambiguator', 'fileDisambiguator']), ''),
        sha256_before: asString(pick(rec, ['sha256_before', 'sha256Before']), ''),
        status: asString(pick(rec, ['status']), 'unknown'),
        baseline: normalizeDisambiguationRepairBaseline(pick(rec, ['baseline'])),
        output_hashes: normalizeDisambiguationRepairOutputHashes(pick(rec, ['output_hashes', 'outputHashes'])),
        applied_actions: pickArray<string>(rec, ['applied_actions', 'appliedActions']),
        rollback_state: pick(rec, ['rollback_state', 'rollbackState']) ? asString(pick(rec, ['rollback_state', 'rollbackState'])) : null,
    };
}

/**
 * Normalizes a disambiguation repair plan (dry-run) or execution report
 */
export function normalizeDisambiguationRepairReport(raw: unknown): DisambiguationRepairReport {
    const rec = asRecord(raw);
    return {
        dry_run: pick(rec, ['dry_run', 'dryRun']) !== false,
        items: pickArray<unknown>(rec, ['items']).map(normalizeDisambiguationRepairItem),
        total_candidates: pickNumber(rec, ['total_candidates', 'totalCandidates']),
        total_renamed: pickNumber(rec, ['total_renamed', 'totalRenamed']),
        total_skipped: pickNumber(rec, ['total_skipped', 'totalSkipped']),
        errors: pickArray<string>(rec, ['errors']),
        applied_actions: pickArray<string>(rec, ['applied_actions', 'appliedActions']),
        rollback_state: pick(rec, ['rollback_state', 'rollbackState']) ? asString(pick(rec, ['rollback_state', 'rollbackState'])) : null,
        cancelled: pick(rec, ['cancelled']) === true,
    };
}

/**
 * S143B/S159: Generate a non-mutating dry-run plan for retroactive track version disambiguation repair
 */
export async function planDisambiguationRepair(): Promise<DisambiguationRepairReport> {
    const raw = await invokeCommand<unknown>('plan_disambiguation_repair');
    return normalizeDisambiguationRepairReport(raw);
}

/** #885: stops the repair plan that is being computed. */
export async function cancelDisambiguationPlan(): Promise<void> {
    await invokeCommand<unknown>('cancel_disambiguation_plan');
}

/** #885: stops disambiguation repair execution before starting the next track. */
export async function cancelDisambiguationRepair(): Promise<void> {
    await invokeCommand<unknown>('cancel_disambiguation_repair');
}

/**
 * S143B/S159: Execute the disambiguation repair plan (SHA-256 verified renames + LRC sidecars,
 * SQLite transaction with filesystem rollback on failure)
 */
export async function executeDisambiguationRepair(
    plan: DisambiguationRepairReport,
    confirmed: boolean
): Promise<DisambiguationRepairReport> {
    if (confirmed !== true) {
        throw new Error('executeDisambiguationRepair: execution requires explicit confirmation (confirmed: true)');
    }
    if (!plan || typeof plan !== 'object' || !Array.isArray(plan.items) || plan.items.length === 0) {
        throw new Error('executeDisambiguationRepair: a non-empty disambiguation repair plan is required');
    }

    const raw = await invokeCommand<unknown>('execute_disambiguation_repair', { plan, confirmed });
    return normalizeDisambiguationRepairReport(raw);
}

/**
 * #716: normalizes a plan/report of files renamed with a MusicBrainz ID by the #712 bug
 */
export function normalizeUuidRenameRevertReport(raw: unknown): UuidRenameRevertReport {
    const rec = asRecord(raw);
    return {
        dry_run: pick(rec, ['dry_run', 'dryRun']) !== false,
        items: pickArray<unknown>(rec, ['items']).map((entry): UuidRenameItem => {
            const item = asRecord(entry);
            const lrc = pick(item, ['current_lrc_path', 'currentLrcPath']);
            const targetLrc = pick(item, ['target_lrc_path', 'targetLrcPath']);
            const rollback = pick(item, ['rollback_state', 'rollbackState']);
            return {
                track_id: pickNumber(item, ['track_id', 'trackId']),
                download_id: pickNumber(item, ['download_id', 'downloadId']),
                track_title: asString(pick(item, ['track_title', 'trackTitle']), ''),
                uuid: asString(pick(item, ['uuid']), ''),
                current_audio_path: asString(pick(item, ['current_audio_path', 'currentAudioPath']), ''),
                target_audio_path: asString(pick(item, ['target_audio_path', 'targetAudioPath']), ''),
                current_lrc_path: lrc ? asString(lrc) : null,
                target_lrc_path: targetLrc ? asString(targetLrc) : null,
                evidence: pickArray<string>(item, ['evidence']),
                status: asString(pick(item, ['status']), 'unknown'),
                baseline: normalizeDisambiguationRepairBaseline(pick(item, ['baseline'])),
                applied_actions: pickArray<string>(item, ['applied_actions', 'appliedActions']),
                rollback_state: rollback ? asString(rollback) : null,
            };
        }),
        total_candidates: pickNumber(rec, ['total_candidates', 'totalCandidates']),
        total_ready: pickNumber(rec, ['total_ready', 'totalReady']),
        total_restored: pickNumber(rec, ['total_restored', 'totalRestored']),
        total_skipped: pickNumber(rec, ['total_skipped', 'totalSkipped']),
        errors: pickArray<string>(rec, ['errors']),
    };
}

/**
 * #716: read-only list of files renamed to `NN - Title [<uuid>].ext`
 */
export async function planUuidRenameRevert(): Promise<UuidRenameRevertReport> {
    const raw = await invokeCommand<unknown>('plan_uuid_rename_revert');
    return normalizeUuidRenameRevertReport(raw);
}

/**
 * #716: restore the reviewed renames (audio + sibling .lrc), only after explicit confirmation
 */
export async function executeUuidRenameRevert(
    plan: UuidRenameRevertReport,
    confirmed: boolean
): Promise<UuidRenameRevertReport> {
    if (confirmed !== true) {
        throw new Error('executeUuidRenameRevert: execution requires explicit confirmation (confirmed: true)');
    }
    if (!plan || typeof plan !== 'object' || !Array.isArray(plan.items) || plan.items.length === 0) {
        throw new Error('executeUuidRenameRevert: a non-empty plan is required');
    }
    const raw = await invokeCommand<unknown>('execute_uuid_rename_revert', { plan, confirmed });
    return normalizeUuidRenameRevertReport(raw);
}

/**
 * Normalizes a single operation recovery detail item
 */
export function normalizeRecoveryDetail(raw: unknown): OperationRecoveryDetail {
    const rec = asRecord(raw);
    const new_status = asString(pick(rec, ['new_status', 'newStatus', 'status']), 'unknown');
    const defaultLabel = new_status === 'recovered'
        ? 'Recovered after restart'
        : new_status === 'interrupted'
            ? 'Interrupted — retry available'
            : new_status === 'failed_terminal'
                ? 'Failed terminal — user action required'
                : 'Status pending';

    return {
        operation_id: asString(pick(rec, ['operation_id', 'operationId', 'id']), ''),
        operation_type: asString(pick(rec, ['operation_type', 'operationType']), 'unknown'),
        previous_status: asString(pick(rec, ['previous_status', 'previousStatus']), 'unknown'),
        new_status,
        phase: asString(pick(rec, ['phase']), 'unknown'),
        action_taken: asString(pick(rec, ['action_taken', 'actionTaken']), ''),
        message: asString(pick(rec, ['message']), ''),
        ui_label: asString(pick(rec, ['ui_label', 'uiLabel']), defaultLabel),
        error_taxonomy: pick(rec, ['error_taxonomy', 'errorTaxonomy']) ? asString(pick(rec, ['error_taxonomy', 'errorTaxonomy'])) : null,
    };
}

/**
 * Normalizes a post-crash recovery audit summary
 */
export function normalizeRecoveryAuditSummary(raw: unknown): RecoveryAuditSummary {
    const rec = asRecord(raw);
    const details = asArray(pick(rec, ['details'])).map(normalizeRecoveryDetail);
    return {
        total_journal_scanned: pickNumber(rec, ['total_journal_scanned', 'totalJournalScanned']),
        active_operations_found: pickNumber(rec, ['active_operations_found', 'activeOperationsFound']),
        recovered_count: pickNumber(rec, ['recovered_count', 'recoveredCount']),
        interrupted_retryable_count: pickNumber(rec, ['interrupted_retryable_count', 'interruptedRetryableCount']),
        failed_terminal_count: pickNumber(rec, ['failed_terminal_count', 'failedTerminalCount']),
        cleaned_staging_files: pickNumber(rec, ['cleaned_staging_files', 'cleanedStagingFiles']),
        details,
    };
}

/**
 * S167: Query aggregate post-crash recovery audit summary and details
 */
export async function getRecoveryAuditSummary(): Promise<RecoveryAuditSummary> {
    const raw = await invokeCommand<unknown>('get_recovery_audit_summary');
    return normalizeRecoveryAuditSummary(raw);
}

/**
 * S167: Trigger manual/startup post-crash reconciliation
 */
export async function triggerStartupReconciliation(): Promise<RecoveryAuditSummary> {
    const raw = await invokeCommand<unknown>('trigger_startup_reconciliation');
    return normalizeRecoveryAuditSummary(raw);
}

/**
 * Normalizes concurrency statistics summary
 */
export function normalizeConcurrencyStatsSummary(raw: unknown): ConcurrencyStatsSummary {
    const rec = asRecord(raw);
    return {
        total_acquisitions: pickNumber(rec, ['total_acquisitions', 'totalAcquisitions']),
        contended_acquisitions: pickNumber(rec, ['contended_acquisitions', 'contendedAcquisitions']),
        timeouts: pickNumber(rec, ['timeouts']),
        active_locks_count: pickNumber(rec, ['active_locks_count', 'activeLocksCount']),
        max_wait_duration_ms: pickNumber(rec, ['max_wait_duration_ms', 'maxWaitDurationMs']),
        max_held_duration_ms: pickNumber(rec, ['max_held_duration_ms', 'maxHeldDurationMs']),
    };
}

/**
 * S168: Get concurrency statistics summary
 */
export async function getConcurrencyStatsSummary(): Promise<ConcurrencyStatsSummary> {
    const raw = await invokeCommand<unknown>('get_concurrency_stats_summary');
    return normalizeConcurrencyStatsSummary(raw);
}

/**
 * S168: Get active redacted concurrency lock hashes
 */
export async function getActiveConcurrencyLocks(): Promise<string[]> {
    const raw = await invokeCommand<unknown>('get_active_concurrency_locks');
    return asArray<string>(raw).filter((item): item is string => typeof item === 'string' && item.trim().length > 0);
}

// Re-export concurrency and resilience tools
export {
    createConcurrencyGuard,
    createLatestAsyncCaller,
    createAsyncQueue,
    executeWithRecovery,
    isRetryableError,
    createOperationRecoveryTracker,
    type ConcurrencyGuard,
    type ConcurrencyGuardOptions,
    type LatestAsyncCaller,
    type LatestAsyncResult,
    type RetryOptions,
    type TrackedOperation,
    type OperationRecoveryState,
};

/** MusicBrainz tag reconciliation report (matches Rust MusicBrainzTagReconciliationReport). */
export interface MusicBrainzTagReconciliationReport {
    [key: string]: unknown;
}

/**
 * Reconcile physical FLAC Vorbis comments (MUSICBRAINZ_TRACKID) with the
 * SQLite tracks.musicbrainz_id column (TASK-84).
 */
export async function reconcileMusicbrainzTags(pathOverride?: string): Promise<MusicBrainzTagReconciliationReport> {
    const raw = await invokeCommand<unknown>('reconcile_musicbrainz_tags', {
        pathOverride: pathOverride ?? null
    });
    return asRecord(raw) ?? {};
}

// Export as namespace
export const metadataApi = {
    batchEnrichMetadata,
    enrichAllNeeding,
    startLibraryEnrichment,
    previewLibraryEnrichment,
    cancelLibraryEnrichment,
    getLibraryEnrichmentStatus,
    fetchMissingCoverArt,
    matchMusicBrainz,
    applyMusicBrainzMatch,
    autoMatchMusicBrainz,
    enrichMetadataMusicBrainz,
    enrichGenreLastfm,
    checkFingerprintAvailable,
    identifyAudio,
    batchIdentifyAudio,
    findAudioDuplicates,
    updateTrackMetadata,
    batchUpdateTrackMetadata,
    writeTrackTags,
    readTrackTags,
    planCountryTagRepair,
    applyCountryTagRepair,
    getMetadataStats,
    getTracksNeedingMetadata,
    getTidalRepairDryRun,
    applyTidalRepairPlan,
    getRepairHistory,
    auditCatalogIdentity,
    planCatalogIdentityRepair,
    applyCatalogIdentityRepair,
    getRecoveryAuditSummary,
    triggerStartupReconciliation,
    reconcileMusicbrainzTags,
    getConcurrencyStatsSummary,
    getActiveConcurrencyLocks,
    createConcurrencyGuard,
    createLatestAsyncCaller,
    createAsyncQueue,
    executeWithRecovery,
    isRetryableError,
    createOperationRecoveryTracker,
};



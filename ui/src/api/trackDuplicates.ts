/**
 * API de la vista de duplicados (107b, issue #447).
 *
 * Única puerta a los comandos de duplicados: la vista no llama a `invoke`.
 * El backend devuelve los clústeres de las vistas de 0131 y las fusiones
 * propuestas; aquí solo se normaliza el payload para que un campo ausente no
 * rompa el render.
 */

import { invokeCommand } from './tauri';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';
import { asArray, asBoolean, asNumber, asRecord, asString, pickArray } from './normalize';
import type {
    DuplicateCluster,
    DuplicateClusterKey,
    DuplicateDismissalGroup,
    DuplicateFieldDiff,
    DuplicateReason,
    DuplicateTrack,
    DuplicateTrackAccount,
    DuplicateTrackSource,
    MergeGroup,
    MergeProposal,
    TrackDuplicateDismissal,
    TrackMerge,
    TrackMergeItem,
    TrackMergeItemAction,
    TrackMergeSide,
    TrackMergeStatus,
} from './types';

function normalizeReason(value: unknown): DuplicateReason {
    return value === 'fingerprint' ? 'fingerprint' : 'isrc';
}

function normalizeKey(raw: unknown): DuplicateClusterKey {
    const rec = asRecord(raw) ?? {};
    return {
        trackId: asNumber(rec.trackId ?? rec.track_id),
        reason: normalizeReason(rec.reason),
        keyValue: asString(rec.keyValue ?? rec.key_value),
    };
}

function normalizeSource(raw: unknown): DuplicateTrackSource {
    const rec = asRecord(raw) ?? {};
    return {
        trackId: asNumber(rec.trackId ?? rec.track_id),
        serviceId: asNumber(rec.serviceId ?? rec.service_id),
        serviceName: asString(rec.serviceName ?? rec.service_name),
        serviceTrackId: asString(rec.serviceTrackId ?? rec.service_track_id),
        format: (rec.format ?? null) as string | null,
        bitDepth: (rec.bitDepth ?? rec.bit_depth ?? null) as number | null,
        sampleRate: (rec.sampleRate ?? rec.sample_rate ?? null) as number | null,
        bitrate: (rec.bitrate ?? null) as number | null,
        qualityScore: (rec.qualityScore ?? rec.quality_score ?? null) as number | null,
        available: asBoolean(rec.available, true),
        availabilityStatus: asString(rec.availabilityStatus ?? rec.availability_status, 'unknown_unchecked'),
        availabilityReason: (rec.availabilityReason ?? rec.availability_reason ?? null) as string | null,
        lastChecked: (rec.lastChecked ?? rec.last_checked ?? null) as string | null,
    };
}

function normalizeAccount(raw: unknown): DuplicateTrackAccount {
    const rec = asRecord(raw) ?? {};
    return {
        accountId: asNumber(rec.accountId ?? rec.account_id),
        displayName: (rec.displayName ?? rec.display_name ?? null) as string | null,
        serviceName: asString(rec.serviceName ?? rec.service_name),
        collections: pickArray<string>(rec, ['collections']).filter(
            (value): value is string => typeof value === 'string'
        ),
    };
}

function normalizeTrack(raw: unknown): DuplicateTrack {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        title: asString(rec.title),
        artistName: (rec.artistName ?? rec.artist_name ?? null) as string | null,
        albumName: (rec.albumName ?? rec.album_name ?? null) as string | null,
        durationMs: (rec.durationMs ?? rec.duration_ms ?? null) as number | null,
        trackNumber: (rec.trackNumber ?? rec.track_number ?? null) as number | null,
        discNumber: (rec.discNumber ?? rec.disc_number ?? null) as number | null,
        isrc: (rec.isrc ?? null) as string | null,
        acoustidFingerprint: (rec.acoustidFingerprint ?? rec.acoustid_fingerprint ?? null) as string | null,
        audioQuality: (rec.audioQuality ?? rec.audio_quality ?? null) as string | null,
        genre: (rec.genre ?? null) as string | null,
        releaseYear: (rec.releaseYear ?? rec.release_year ?? null) as number | null,
        musicbrainzId: (rec.musicbrainzId ?? rec.musicbrainz_id ?? null) as string | null,
        explicit: asBoolean(rec.explicit),
        downloadStatus: asString(rec.downloadStatus ?? rec.download_status, 'not_downloaded'),
        downloadQuality: (rec.downloadQuality ?? rec.download_quality ?? null) as string | null,
        sources: pickArray<unknown>(rec, ['sources']).map(normalizeSource),
        accounts: pickArray<unknown>(rec, ['accounts']).map(normalizeAccount),
    };
}

function normalizeCluster(raw: unknown): DuplicateCluster {
    const rec = asRecord(raw) ?? {};
    const reasons = pickArray<unknown>(rec, ['reasons'])
        .map(normalizeReason)
        .filter((reason, index, all) => all.indexOf(reason) === index);
    return {
        clusterId: asNumber(rec.clusterId ?? rec.cluster_id),
        reasons,
        keys: pickArray<unknown>(rec, ['keys']).map(normalizeKey),
        tracks: pickArray<unknown>(rec, ['tracks']).map(normalizeTrack),
    };
}

function normalizeDiff(raw: unknown): DuplicateFieldDiff {
    const rec = asRecord(raw) ?? {};
    return {
        field: asString(rec.field),
        label: asString(rec.label, asString(rec.field)),
        sourceValue: (rec.sourceValue ?? rec.source_value ?? null) as string | null,
        targetValue: (rec.targetValue ?? rec.target_value ?? null) as string | null,
        differs: asBoolean(rec.differs),
    };
}

function normalizeMergeItemAction(value: unknown): TrackMergeItemAction {
    return value === 'absorbed' || value === 'kept' || value === 'updated' || value === 'inserted'
        ? value
        : 'moved';
}

function normalizeMergeStatus(value: unknown): TrackMergeStatus {
    return value === 'undone' ? 'undone' : 'applied';
}

function normalizeMergeItem(raw: unknown): TrackMergeItem {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        tableName: asString(rec.tableName ?? rec.table_name),
        rowId: asNumber(rec.rowId ?? rec.row_id),
        action: normalizeMergeItemAction(rec.action),
        beforeJson: asString(rec.beforeJson ?? rec.before_json),
        afterJson: (rec.afterJson ?? rec.after_json ?? null) as string | null,
        conflictRowId: (rec.conflictRowId ?? rec.conflict_row_id ?? null) as number | null,
    };
}

function normalizeMergeSide(raw: unknown): TrackMergeSide {
    const rec = asRecord(raw) ?? {};
    return {
        title: (rec.title ?? null) as string | null,
        artist: (rec.artist ?? null) as string | null,
        album: (rec.album ?? null) as string | null,
    };
}

function normalizeMerge(raw: unknown): TrackMerge {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        sourceTrackId: asNumber(rec.sourceTrackId ?? rec.source_track_id),
        targetTrackId: asNumber(rec.targetTrackId ?? rec.target_track_id),
        reason: asString(rec.reason),
        evidenceJson: asString(rec.evidenceJson ?? rec.evidence_json),
        status: normalizeMergeStatus(rec.status),
        createdAt: asString(rec.createdAt ?? rec.created_at),
        undoneAt: (rec.undoneAt ?? rec.undone_at ?? null) as string | null,
        source: normalizeMergeSide(rec.source),
        target: normalizeMergeSide(rec.target),
        items: pickArray<unknown>(rec, ['items']).map(normalizeMergeItem),
    };
}

/** Clústeres vigentes con motivos, pistas, fuentes, cuentas y calidad. */
export async function getTrackDuplicateClusters(): Promise<DuplicateCluster[]> {
    const raw = await invokeCommand<unknown>('get_track_duplicate_clusters');
    return asArray(raw).map(normalizeCluster);
}

/** Fusiones que propone la puerta de identidad (#779). Solo lee. */
export async function getTrackMergeProposals(): Promise<MergeProposal[]> {
    const raw = await invokeCommand<unknown>('get_track_merge_proposals');
    return asArray(raw).map((value) => {
        const rec = asRecord(value) ?? {};
        return {
            rule: rec.rule === 'same_song' ? ('same_song' as const) : ('identity' as const),
            keep: normalizeTrack(rec.keep),
            merge: pickArray<unknown>(rec, ['merge']).map(normalizeTrack),
        };
    });
}

/** Aplica los grupos confirmados, todos o ninguno; devuelve las filas plegadas. */
export async function applyTrackMergeProposals(groups: MergeGroup[]): Promise<number> {
    const raw = await invokeCommand<unknown>('apply_track_merge_proposals', { groups });
    invalidateLibraryPages('library-action');
    return asNumber(raw);
}

/** Diff campo a campo de dos pistas del mismo clúster. */
export async function getTrackDuplicateDiff(
    sourceTrackId: number,
    targetTrackId: number
): Promise<DuplicateFieldDiff[]> {
    const raw = await invokeCommand<unknown>('get_track_duplicate_diff', {
        sourceTrackId,
        targetTrackId,
    });
    return asArray(raw).map(normalizeDiff);
}

/** Fusión manual: pliega `sourceTrackId` en `targetTrackId`. */
export async function mergeTrackDuplicates(
    sourceTrackId: number,
    targetTrackId: number
): Promise<TrackMerge> {
    const raw = await invokeCommand<unknown>('merge_track_duplicates', {
        sourceTrackId,
        targetTrackId,
    });
    invalidateLibraryPages('library-action');
    return normalizeMerge(raw);
}

/** Motivos por los que la fusión no se puede deshacer ahora; vacío = sí. */
export async function getTrackMergeUndoBlockers(mergeId: number): Promise<string[]> {
    const raw = await invokeCommand<unknown>('get_track_merge_undo_blockers', { mergeId });
    return asArray<unknown>(raw).filter((value): value is string => typeof value === 'string');
}

/** Deshace una fusión vigente (todo o nada). */
export async function undoTrackMerge(mergeId: number): Promise<TrackMerge> {
    const raw = await invokeCommand<unknown>('undo_track_merge', { mergeId });
    invalidateLibraryPages('library-action');
    return normalizeMerge(raw);
}

/** Registro de fusiones, la más reciente primero. */
export async function getTrackMerges(): Promise<TrackMerge[]> {
    const raw = await invokeCommand<unknown>('get_track_merges');
    return asArray(raw).map(normalizeMerge);
}

function normalizeDismissal(raw: unknown): TrackDuplicateDismissal {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        trackId: asNumber(rec.trackId ?? rec.track_id),
        linkedTrackId: asNumber(rec.linkedTrackId ?? rec.linked_track_id),
        reason: normalizeReason(rec.reason),
        keyValue: asString(rec.keyValue ?? rec.key_value),
        createdAt: asString(rec.createdAt ?? rec.created_at),
        undoneAt: (rec.undoneAt ?? rec.undone_at ?? null) as string | null,
        trackTitle: (rec.trackTitle ?? rec.track_title ?? null) as string | null,
        trackArtist: (rec.trackArtist ?? rec.track_artist ?? null) as string | null,
        linkedTrackTitle: (rec.linkedTrackTitle ?? rec.linked_track_title ?? null) as string | null,
        linkedTrackArtist: (rec.linkedTrackArtist ?? rec.linked_track_artist ?? null) as string | null,
    };
}

/** «Not duplicates»: descarta todas las parejas de cada grupo, todo o nada. */
export async function dismissTrackDuplicates(groups: DuplicateDismissalGroup[]): Promise<number> {
    const raw = await invokeCommand<unknown>('dismiss_track_duplicates', { groups });
    invalidateLibraryPages('library-action');
    return asNumber(raw);
}

/** Pares descartados, el más reciente primero. */
export async function getTrackDuplicateDismissals(
    includeUndone = false
): Promise<TrackDuplicateDismissal[]> {
    const raw = await invokeCommand<unknown>('list_track_duplicate_dismissals', { includeUndone });
    return asArray(raw).map(normalizeDismissal);
}

/** Deshace un descarte: el par vuelve a los duplicados. */
export async function undoTrackDuplicateDismissal(dismissalId: number): Promise<TrackDuplicateDismissal> {
    const raw = await invokeCommand<unknown>('undo_track_duplicate_dismissal', { dismissalId });
    invalidateLibraryPages('library-action');
    return normalizeDismissal(raw);
}

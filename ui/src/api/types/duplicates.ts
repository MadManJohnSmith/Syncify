/**
 * Tipos de la vista de duplicados (107b, issue #447).
 *
 * Espejo de `src-tauri/src/commands/track_duplicates.rs`. La agrupación NO
 * vive aquí: el backend devuelve los clústeres de las vistas de 0131 y las
 * fusiones propuestas por la puerta de identidad; la UI solo pinta motivos,
 * pistas, diff, fuentes, cuentas y calidad.
 */

export type DuplicateReason = 'isrc' | 'fingerprint';

export interface DuplicateClusterKey {
    trackId: number;
    reason: DuplicateReason;
    keyValue: string;
}

export interface DuplicateTrackSource {
    trackId: number;
    serviceId: number;
    serviceName: string;
    serviceTrackId: string;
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

export interface DuplicateTrackAccount {
    accountId: number;
    displayName: string | null;
    serviceName: string;
    collections: string[];
}

export interface DuplicateTrack {
    id: number;
    title: string;
    artistName: string | null;
    albumName: string | null;
    durationMs: number | null;
    trackNumber: number | null;
    discNumber: number | null;
    isrc: string | null;
    acoustidFingerprint: string | null;
    audioQuality: string | null;
    genre: string | null;
    releaseYear: number | null;
    musicbrainzId: string | null;
    explicit: boolean;
    downloadStatus: string;
    downloadQuality: string | null;
    sources: DuplicateTrackSource[];
    accounts: DuplicateTrackAccount[];
}

export interface DuplicateCluster {
    clusterId: number;
    reasons: DuplicateReason[];
    keys: DuplicateClusterKey[];
    tracks: DuplicateTrack[];
}

/** Filas de una misma grabación (#779): la que queda y las que se pliegan. */
export interface MergeProposal {
    /** `identity` (#779) o `same_song` (#814: otro ISRC, pide revisión). */
    rule: 'identity' | 'same_song';
    keep: DuplicateTrack;
    merge: DuplicateTrack[];
}

export interface MergeGroup {
    keepTrackId: number;
    mergeTrackIds: number[];
}

export interface DuplicateFieldDiff {
    field: string;
    label: string;
    sourceValue: string | null;
    targetValue: string | null;
    differs: boolean;
}

export type TrackMergeItemAction = 'moved' | 'absorbed' | 'kept' | 'updated' | 'inserted';

export interface TrackMergeItem {
    id: number;
    tableName: string;
    rowId: number;
    action: TrackMergeItemAction;
    beforeJson: string;
    afterJson: string | null;
    conflictRowId: number | null;
}

export type TrackMergeStatus = 'applied' | 'undone';

export interface TrackMergeSide {
    title: string | null;
    artist: string | null;
    album: string | null;
}

export interface TrackMerge {
    id: number;
    sourceTrackId: number;
    targetTrackId: number;
    reason: string;
    evidenceJson: string;
    status: TrackMergeStatus;
    createdAt: string;
    undoneAt: string | null;
    source: TrackMergeSide;
    target: TrackMergeSide;
    items: TrackMergeItem[];
}

/** Pistas que comparten una clave y que no son la misma canción. */
export interface DuplicateDismissalGroup {
    trackIds: number[];
    reason: DuplicateReason;
    keyValue: string;
}

export interface TrackDuplicateDismissal {
    id: number;
    trackId: number;
    linkedTrackId: number;
    reason: DuplicateReason;
    keyValue: string;
    createdAt: string;
    undoneAt: string | null;
    trackTitle: string | null;
    trackArtist: string | null;
    linkedTrackTitle: string | null;
    linkedTrackArtist: string | null;
}

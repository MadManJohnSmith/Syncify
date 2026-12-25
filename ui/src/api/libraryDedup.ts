/**
 * API de la limpieza de álbumes y artistas repetidos (#815, #816).
 *
 * Única puerta a `preview_library_dedup` y `apply_library_dedup`: la vista no
 * llama a `invoke`. La vista previa no escribe; aplicar vuelve a detectar en
 * el backend y rechaza lo que cambió desde que se mostró.
 */

import { invokeCommand } from './tauri';
import { asArray, asBoolean, asNumber, asRecord, asString } from './normalize';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';

export interface DedupAlbumRef {
    id: number;
    title: string;
    artist: string | null;
    upc: string | null;
    releaseYear: number | null;
    trackCount: number;
    declaredTracks: number | null;
    isFavorite: boolean;
    isStub: boolean;
}

export interface DedupAlbumGroup {
    /** `upc`, `title_artist_tracks` o `title_artist_partial`. */
    basis: string;
    keep: DedupAlbumRef;
    merge: DedupAlbumRef[];
}

export interface DedupArtistRef {
    id: number;
    name: string;
    trackCount: number;
    albumCount: number;
    isFavorite: boolean;
    hasExternalId: boolean;
}

export interface DedupArtistGroup {
    keep: DedupArtistRef;
    merge: DedupArtistRef[];
    evidence: string[];
}

export interface LibraryDedupPreview {
    albums: DedupAlbumGroup[];
    artists: DedupArtistGroup[];
    hiddenEmptyAlbums: number;
}

export interface DedupGroupIds {
    keepId: number;
    mergeIds: number[];
}

export interface LibraryDedupApplied {
    albumsMerged: number;
    artistsMerged: number;
}

function nullableNumber(value: unknown): number | null {
    return typeof value === 'number' ? value : null;
}

function nullableString(value: unknown): string | null {
    return typeof value === 'string' ? value : null;
}

function normalizeAlbum(raw: unknown): DedupAlbumRef {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        title: asString(rec.title),
        artist: nullableString(rec.artist),
        upc: nullableString(rec.upc),
        releaseYear: nullableNumber(rec.releaseYear ?? rec.release_year),
        trackCount: asNumber(rec.trackCount ?? rec.track_count),
        declaredTracks: nullableNumber(rec.declaredTracks ?? rec.declared_tracks),
        isFavorite: asBoolean(rec.isFavorite ?? rec.is_favorite),
        isStub: asBoolean(rec.isStub ?? rec.is_stub),
    };
}

function normalizeArtist(raw: unknown): DedupArtistRef {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        name: asString(rec.name),
        trackCount: asNumber(rec.trackCount ?? rec.track_count),
        albumCount: asNumber(rec.albumCount ?? rec.album_count),
        isFavorite: asBoolean(rec.isFavorite ?? rec.is_favorite),
        hasExternalId: asBoolean(rec.hasExternalId ?? rec.has_external_id),
    };
}

/** Qué álbumes y artistas se fusionarían. No escribe. */
export async function previewLibraryDedup(): Promise<LibraryDedupPreview> {
    const raw = await invokeCommand<unknown>('preview_library_dedup');
    const rec = asRecord(raw) ?? {};
    return {
        albums: asArray(rec.albums).map((value) => {
            const group = asRecord(value) ?? {};
            return {
                basis: asString(group.basis),
                keep: normalizeAlbum(group.keep),
                merge: asArray(group.merge).map(normalizeAlbum),
            };
        }),
        artists: asArray(rec.artists).map((value) => {
            const group = asRecord(value) ?? {};
            return {
                keep: normalizeArtist(group.keep),
                merge: asArray(group.merge).map(normalizeArtist),
                evidence: asArray(group.evidence).filter(
                    (item): item is string => typeof item === 'string'
                ),
            };
        }),
        hiddenEmptyAlbums: asNumber(rec.hiddenEmptyAlbums ?? rec.hidden_empty_albums),
    };
}

/** Aplica los grupos confirmados, todos o ninguno. */
export async function applyLibraryDedup(
    albums: DedupGroupIds[],
    artists: DedupGroupIds[]
): Promise<LibraryDedupApplied> {
    const raw = await invokeCommand<unknown>('apply_library_dedup', { albums, artists });
    invalidateLibraryPages('library-action');
    const rec = asRecord(raw) ?? {};
    return {
        albumsMerged: asNumber(rec.albumsMerged ?? rec.albums_merged),
        artistsMerged: asNumber(rec.artistsMerged ?? rec.artists_merged),
    };
}

/** #81/#890: datos guardados por arreglar (ISRC, fechas, fuentes de Apple). */
export interface LibraryRepairReport {
    isrcFixable: number;
    isrcConflicts: number;
    datesFixable: number;
    appleFixable: number;
    appleUnresolved: number;
    tracksWithoutIsrc: number;
    duplicateGroups: number;
}

export interface LibraryRepairApplied {
    before: LibraryRepairReport;
    after: LibraryRepairReport;
    /** Copia previa de la base; `null` si no había nada que cambiar. */
    backup: string | null;
}

function normalizeRepair(raw: unknown): LibraryRepairReport {
    const rec = asRecord(raw) ?? {};
    return {
        isrcFixable: asNumber(rec.isrcFixable),
        isrcConflicts: asNumber(rec.isrcConflicts),
        datesFixable: asNumber(rec.datesFixable),
        appleFixable: asNumber(rec.appleFixable),
        appleUnresolved: asNumber(rec.appleUnresolved),
        tracksWithoutIsrc: asNumber(rec.tracksWithoutIsrc),
        duplicateGroups: asNumber(rec.duplicateGroups),
    };
}

/** Qué se arreglaría. No escribe. */
export async function previewLibraryRepair(): Promise<LibraryRepairReport> {
    return normalizeRepair(await invokeCommand<unknown>('preview_library_repair'));
}

/** Copia la base y aplica los arreglos. No borra filas. */
export async function applyLibraryRepair(): Promise<LibraryRepairApplied> {
    const raw = await invokeCommand<unknown>('apply_library_repair');
    invalidateLibraryPages('library-action');
    const rec = asRecord(raw) ?? {};
    return {
        before: normalizeRepair(rec.before),
        after: normalizeRepair(rec.after),
        backup: nullableString(rec.backup),
    };
}

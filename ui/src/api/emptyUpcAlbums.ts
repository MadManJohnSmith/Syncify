/**
 * API de la cola de álbumes vacíos con UPC (ADR-0027 §6).
 *
 * Única puerta a sus cuatro comandos. Nada aquí borra un álbum: conservar y
 * descartar solo lo sacan de la cola; ligar lo fusiona con su único gemelo,
 * con copia previa de la base en el backend.
 */

import { invokeCommand } from './tauri';
import { asArray, asNumber, asRecord, asString } from './normalize';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';

export type EmptyUpcAlbumClass = 'linkable' | 'ambiguous' | 'no_twin';
export type EmptyUpcAlbumChoice = 'kept' | 'dismissed';

export interface EmptyUpcAlbumRef {
    id: number;
    title: string;
    artist: string | null;
    upc: string | null;
    trackCount: number;
    isFavorite: boolean;
}

export interface EmptyUpcAlbum {
    album: EmptyUpcAlbumRef;
    class: EmptyUpcAlbumClass;
    twins: EmptyUpcAlbumRef[];
    decision: { id: number; decision: EmptyUpcAlbumChoice } | null;
}

export interface EmptyUpcAlbumList {
    albums: EmptyUpcAlbum[];
    totalPending: number;
    decided: EmptyUpcAlbum[];
    decidedCount: number;
}

function nullableString(value: unknown): string | null {
    return typeof value === 'string' ? value : null;
}

function normalizeRef(raw: unknown): EmptyUpcAlbumRef {
    const rec = asRecord(raw) ?? {};
    return {
        id: asNumber(rec.id),
        title: asString(rec.title),
        artist: nullableString(rec.artist),
        upc: nullableString(rec.upc),
        trackCount: asNumber(rec.trackCount),
        isFavorite: rec.isFavorite === true,
    };
}

function normalizeRow(raw: unknown): EmptyUpcAlbum {
    const rec = asRecord(raw) ?? {};
    const decision = asRecord(rec.decision);
    return {
        album: normalizeRef(rec.album),
        // Una clase desconocida nunca ofrece ligar.
        class: rec.class === 'linkable' || rec.class === 'no_twin' ? rec.class : 'ambiguous',
        twins: asArray(rec.twins).map(normalizeRef),
        decision: decision
            ? { id: asNumber(decision.id), decision: decision.decision === 'kept' ? 'kept' : 'dismissed' }
            : null,
    };
}

export async function listEmptyUpcAlbums(includeDecided: boolean, limit: number): Promise<EmptyUpcAlbumList> {
    const raw = await invokeCommand<unknown>('list_empty_upc_albums', { includeDecided, limit });
    const rec = asRecord(raw) ?? {};
    return {
        albums: asArray(rec.albums).map(normalizeRow),
        totalPending: asNumber(rec.totalPending),
        decided: asArray(rec.decided).map(normalizeRow),
        decidedCount: asNumber(rec.decidedCount),
    };
}

export async function decideEmptyUpcAlbum(albumId: number, decision: EmptyUpcAlbumChoice): Promise<void> {
    await invokeCommand<unknown>('decide_empty_upc_album', { albumId, decision });
}

export async function undoEmptyUpcAlbumDecision(decisionId: number): Promise<void> {
    await invokeCommand<unknown>('undo_empty_upc_album_decision', { decisionId });
}

export async function linkEmptyUpcAlbum(albumId: number, twinId: number): Promise<void> {
    await invokeCommand<unknown>('link_empty_upc_album', { albumId, twinId });
    invalidateLibraryPages('library-action');
}

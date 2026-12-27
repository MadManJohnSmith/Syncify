/**
 * Mixed album editions and unified export (0167): the per-album edition choice,
 * the version picked for a track slot, and export with preview and undo.
 */
import { invokeCommand } from './tauri'
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation'

export type EditionMode = 'unified_auto' | 'single_edition' | 'mixed' | 'separate'
export type ExportLayout = 'unified' | 'by_edition'

export interface EditionAlbum {
    albumId: number
    title: string
    trackCount: number
    declaredTracks: number
    explicit: boolean
}

export interface ExportOperation {
    id: number
    layout: ExportLayout
    status: 'applied' | 'applying'
    createdAt: string
    files: number
}

export interface AlbumEditionSettings {
    albumId: number
    mode: EditionMode
    baseAlbumId: number | null
    exportLayout: ExportLayout
    editions: EditionAlbum[]
    lastExport: ExportOperation | null
}

export interface TagChange {
    tag: string
    from: string | null
    to: string
}

export interface ExportItem {
    kind: 'audio' | 'lyrics' | 'cover'
    downloadId: number | null
    title: string
    editionTitle: string
    oldPath: string
    newPath: string
    discNumber: number | null
    trackNumber: number | null
    tagChanges: TagChange[]
}

export interface ExportPlan {
    albumId: number
    layout: ExportLayout
    libraryRoot: string
    folders: string[]
    items: ExportItem[]
    unchanged: number
    warnings: string[]
    /** Apply only runs the plan that was previewed. */
    token: string
}

export interface ExportResult {
    operationId: number
    files: number
    warnings: string[]
}

export async function getAlbumEditionSettings(albumId: number): Promise<AlbumEditionSettings | null> {
    return invokeCommand<AlbumEditionSettings | null>('get_album_edition_settings', { albumId })
}

export async function setAlbumEditionSettings(
    albumId: number,
    mode: EditionMode,
    baseAlbumId: number | null,
    exportLayout: ExportLayout,
): Promise<void> {
    await invokeCommand<void>('set_album_edition_settings', { albumId, mode, baseAlbumId, exportLayout })
}

/** `trackId: null` goes back to the automatic pick. */
export async function setAlbumTrackVersion(albumId: number, slotKey: string, trackId: number | null): Promise<void> {
    await invokeCommand<void>('set_album_track_version', { albumId, slotKey, trackId })
}

export async function previewAlbumExport(albumId: number, layout: ExportLayout): Promise<ExportPlan> {
    return invokeCommand<ExportPlan>('preview_album_export', { albumId, layout })
}

export async function applyAlbumExport(albumId: number, layout: ExportLayout, token: string): Promise<ExportResult> {
    const result = await invokeCommand<ExportResult>('apply_album_export', { albumId, layout, token })
    invalidateLibraryPages('library-action')
    return result
}

export async function undoAlbumExport(operationId: number): Promise<ExportResult> {
    const result = await invokeCommand<ExportResult>('undo_album_export', { operationId })
    invalidateLibraryPages('library-action')
    return result
}

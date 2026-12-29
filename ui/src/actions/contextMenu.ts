/**
 * Menú contextual central (#49).
 *
 * Aquí, y solo aquí, se decide QUÉ acciones tiene el menú de cada entidad
 * (pista, álbum, artista), en qué orden, con qué texto, icono y atajo, y
 * cuándo se muestran. Cada vista solo aporta los manejadores: los genéricos
 * salen de `useEntityActions()` y una vista puede sustituir alguno (Library
 * usa los suyos para respetar su selección y su caché) o añadir los propios
 * (la cola añade «Move to end» y «Remove from queue»).
 *
 * Para cambiar el menú en toda la app se edita este archivo.
 */

import { favoriteState } from '@/composables/favoriteState'

export interface MenuItem {
    id: string
    label: string
    icon?: string
    /** Icono relleno (favorito activo). */
    iconFilled?: boolean
    shortcut?: string
    danger?: boolean
    disabled?: boolean
    title?: string
    /** Raya antes del elemento. */
    separatorBefore?: boolean
    children?: MenuItem[]
    run?: () => unknown
}

export type MaybeRun = (() => unknown) | undefined

/** Datos de una pista que el menú necesita; todos opcionales salvo id y título. */
export interface TrackMenuSubject {
    id: number
    title: string
    artist?: string | null
    album?: string | null
    coverUrl?: string | null
    services?: readonly string[]
    isFavorite?: boolean
    downloadStatus?: string | null
    durationMs?: number | null
    quality?: string | null
    albumId?: number | null
    artistId?: number | null
    explicit?: boolean | null
}

export interface TrackMenuHandlers {
    playNow?: () => unknown
    playFromHere?: () => unknown
    playNext?: () => unknown
    addToPlayQueue?: () => unknown
    startRadio?: () => unknown
    download?: () => unknown
    downloadFrom?: (service: 'qobuz' | 'tidal' | 'deezer', quality?: 'HI_RES_LOSSLESS' | 'LOSSLESS' | 'HIGH') => unknown
    playlists?: ReadonlyArray<{ id: number; name: string }>
    addToPlaylist?: (playlistId: number) => unknown
    newPlaylist?: () => unknown
    toggleFavorite?: () => unknown
    goToAlbum?: () => unknown
    goToArtist?: () => unknown
    viewOnSpotify?: () => unknown
    viewOnQobuz?: () => unknown
    trackDetail?: () => unknown
    showMetadata?: () => unknown
    showInFolder?: () => unknown
    reDownload?: () => unknown
    deleteAudio?: () => unknown
    removeFromLibrary?: () => unknown
    /** Mostrar atajos de teclado (`Space`, `N`, `D`, `F`) solo en vistas que los vinculan. */
    showShortcuts?: boolean
    /** Acciones propias de la superficie (la cola), al principio del menú. */
    leading?: MenuItem[]
    /** Acciones propias de la superficie, al final del menú. */
    trailing?: MenuItem[]
}

const has = (track: TrackMenuSubject, service: string) =>
    (track.services ?? []).some(s => s.toLowerCase() === service)

function item(id: string, label: string, run: MaybeRun, extra: Partial<MenuItem> = {}): MenuItem | null {
    if (!run && !extra.children) return null
    return { id, label, run, ...extra }
}

function compact(items: Array<MenuItem | null | false | undefined>): MenuItem[] {
    return items.filter((i): i is MenuItem => !!i)
}

/** Menú de una pista. */
export function trackMenu(track: TrackMenuSubject, h: TrackMenuHandlers): MenuItem[] {
    const downloaded = track.downloadStatus === 'downloaded'
    const favorite = favoriteState('track', track.id) ?? !!track.isFavorite
    const downloadChildren = compact([
        item('download-best', 'Best quality', h.download, { icon: 'download' }),
        h.downloadFrom && has(track, 'qobuz') && item('download-qobuz', 'From Qobuz (Hi-Res)', () => h.downloadFrom!('qobuz'), { icon: 'download' }),
        h.downloadFrom && has(track, 'tidal') && {
            id: 'download-tidal',
            label: 'From Tidal',
            icon: 'download',
            children: [
                { id: 'download-tidal-hires', label: 'Hi-Res FLAC (24-bit)', run: () => h.downloadFrom!('tidal', 'HI_RES_LOSSLESS') },
                { id: 'download-tidal-lossless', label: 'FLAC (16/44.1)', run: () => h.downloadFrom!('tidal', 'LOSSLESS') },
                { id: 'download-tidal-high', label: 'AAC 320 (m4a)', run: () => h.downloadFrom!('tidal', 'HIGH') },
            ],
        },
        h.downloadFrom && has(track, 'deezer') && item('download-deezer', 'From Deezer (FLAC)', () => h.downloadFrom!('deezer'), { icon: 'download' }),
    ])
    const playlistChildren = compact([
        item('new-playlist', 'New playlist…', h.newPlaylist, { icon: 'add' }),
        ...(h.addToPlaylist && h.playlists
            ? h.playlists.map((p, i) => ({
                id: `playlist-${p.id}`,
                label: p.name,
                icon: 'queue_music',
                separatorBefore: i === 0,
                run: () => h.addToPlaylist!(p.id),
            }))
            : []),
    ])
    const items = compact([
        ...(h.leading ?? []),
        item('play-now', 'Play now', h.playNow, { icon: 'play_arrow', ...(h.showShortcuts ? { shortcut: 'Space' } : {}), separatorBefore: !!h.leading?.length }),
        item('play-from-here', 'Play from here', h.playFromHere, { icon: 'playlist_play' }),
        item('play-next', 'Play next', h.playNext, { icon: 'queue_play_next', ...(h.showShortcuts ? { shortcut: 'N' } : {}) }),
        item('add-to-queue', 'Add to play queue', h.addToPlayQueue, { icon: 'queue' }),
        item('start-radio', 'Start radio', h.startRadio, { icon: 'radio' }),
        downloadChildren.length > 0 && {
            id: 'download',
            label: 'Download',
            icon: 'download',
            ...(h.showShortcuts ? { shortcut: 'D' } : {}),
            separatorBefore: true,
            run: h.download,
            children: downloadChildren.length > 1 ? downloadChildren : undefined,
        },
        playlistChildren.length > 0 && { id: 'add-to-playlist', label: 'Add to playlist', icon: 'playlist_add', separatorBefore: true, children: playlistChildren },
        item('favorite', favorite ? 'Remove from favorites' : 'Add to favorites', h.toggleFavorite, {
            icon: favorite ? 'favorite' : 'favorite_border',
            iconFilled: favorite,
            ...(h.showShortcuts ? { shortcut: 'F' } : {}),
        }),
        item('go-to-album', 'Go to album', h.goToAlbum, { icon: 'album', separatorBefore: true }),
        item('go-to-artist', 'Go to artist', h.goToArtist, { icon: 'person' }),
        has(track, 'spotify') && item('view-spotify', 'View on Spotify', h.viewOnSpotify, { icon: 'open_in_new', separatorBefore: true }),
        has(track, 'qobuz') && item('view-qobuz', 'View on Qobuz', h.viewOnQobuz, { icon: 'open_in_new' }),
        item('track-detail', 'Track detail', h.trackDetail, { icon: 'right_panel_open', separatorBefore: true }),
        item('show-metadata', 'Show metadata', h.showMetadata, { icon: 'info' }),
        downloaded && item('show-in-folder', 'Show in folder', h.showInFolder, { icon: 'folder' }),
        downloaded && item('re-download', 'Re-download', h.reDownload, { icon: 'refresh' }),
        (downloaded || track.downloadStatus === 'failed') && item('delete-audio', 'Delete audio', h.deleteAudio, { icon: 'audiotrack', danger: true }),
        item('remove-from-library', 'Remove from library', h.removeFromLibrary, { icon: 'delete', danger: true, separatorBefore: true }),
        ...(h.trailing ?? []),
    ])
    return items
}

export interface CollectionMenuHandlers {
    play?: () => unknown
    shuffle?: () => unknown
    addToPlayQueue?: () => unknown
    download?: () => unknown
    open?: () => unknown
    goToArtist?: () => unknown
    toggleFavorite?: () => unknown
    isFavorite?: boolean
}

/** Menú de un álbum (tarjeta o fila). */
export function albumMenu(h: CollectionMenuHandlers): MenuItem[] {
    return compact([
        item('play', 'Play album', h.play, { icon: 'play_arrow' }),
        item('shuffle', 'Shuffle', h.shuffle, { icon: 'shuffle' }),
        item('add-to-queue', 'Add to play queue', h.addToPlayQueue, { icon: 'queue' }),
        item('download', 'Download album', h.download, { icon: 'download', separatorBefore: true }),
        item('favorite', h.isFavorite ? 'Remove from favorites' : 'Add to favorites', h.toggleFavorite, { icon: h.isFavorite ? 'favorite' : 'favorite_border', iconFilled: !!h.isFavorite }),
        item('open', 'Open album', h.open, { icon: 'album', separatorBefore: true }),
        item('go-to-artist', 'Go to artist', h.goToArtist, { icon: 'person' }),
    ])
}

/** Menú de un artista (tarjeta o fila). */
export function artistMenu(h: CollectionMenuHandlers): MenuItem[] {
    return compact([
        item('play', 'Play all', h.play, { icon: 'play_arrow' }),
        item('shuffle', 'Shuffle', h.shuffle, { icon: 'shuffle' }),
        item('download', 'Download all', h.download, { icon: 'download', separatorBefore: true }),
        item('favorite', h.isFavorite ? 'Remove from favorites' : 'Add to favorites', h.toggleFavorite, { icon: h.isFavorite ? 'favorite' : 'favorite_border', iconFilled: !!h.isFavorite }),
        item('open', 'Open artist', h.open, { icon: 'person', separatorBefore: true }),
    ])
}

export interface PlaylistMenuHandlers {
    play?: () => unknown
    open?: () => unknown
    editRules?: () => unknown
    rename?: () => unknown
    canRename?: boolean
    clone?: () => unknown
    canClone?: boolean
    merge?: () => unknown
    canMerge?: boolean
    split?: () => unknown
    canSplit?: boolean
    exportList?: () => unknown
    canExportList?: boolean
    send?: () => unknown
    canSend?: boolean
    remove?: () => unknown
    canRemove?: boolean
}

/** Menú de una playlist (barra lateral o tarjeta). */
export function playlistMenu(h: PlaylistMenuHandlers): MenuItem[] {
    return compact([
        item('play', 'Play', h.play, { icon: 'play_arrow' }),
        item('open', 'Open', h.open, { icon: 'queue_music' }),
        item('edit-smart', 'Edit rules', h.editRules, { icon: 'tune' }),
        item('rename', 'Rename', h.rename, { icon: 'edit', disabled: h.canRename === false }),
        item('clone', 'Clone playlist', h.clone, { icon: 'content_copy', separatorBefore: true, disabled: h.canClone === false }),
        item('merge', 'Merge playlists…', h.merge, { icon: 'call_merge', disabled: h.canMerge === false }),
        item('split', 'Split playlist…', h.split, { icon: 'call_split', disabled: h.canSplit === false }),
        item('export', 'Export track list…', h.exportList, { icon: 'download', separatorBefore: true, disabled: h.canExportList === false }),
        item('send', 'Send to account…', h.send, { icon: 'ios_share', separatorBefore: true, disabled: h.canSend === false }),
        item('delete', 'Delete', h.remove, { icon: 'delete', danger: true, separatorBefore: true, disabled: h.canRemove === false }),
    ])
}

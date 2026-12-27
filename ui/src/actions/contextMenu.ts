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
        item('download-best', 'Best Quality', h.download),
        h.downloadFrom && has(track, 'qobuz') && item('download-qobuz', 'From Qobuz (Hi-Res)', () => h.downloadFrom!('qobuz')),
        h.downloadFrom && has(track, 'tidal') && {
            id: 'download-tidal',
            label: 'From Tidal',
            children: [
                { id: 'download-tidal-hires', label: 'Hi-Res FLAC (24-bit)', run: () => h.downloadFrom!('tidal', 'HI_RES_LOSSLESS') },
                { id: 'download-tidal-lossless', label: 'FLAC (16/44.1)', run: () => h.downloadFrom!('tidal', 'LOSSLESS') },
                { id: 'download-tidal-high', label: 'AAC 320 (m4a)', run: () => h.downloadFrom!('tidal', 'HIGH') },
            ],
        },
        h.downloadFrom && has(track, 'deezer') && item('download-deezer', 'From Deezer (FLAC)', () => h.downloadFrom!('deezer')),
    ])
    const playlistChildren = compact([
        item('new-playlist', 'New Playlist…', h.newPlaylist, { icon: 'add' }),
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
        item('play-now', 'Play Now', h.playNow, { icon: 'play_arrow', shortcut: 'Space', separatorBefore: !!h.leading?.length }),
        item('play-from-here', 'Play From Here', h.playFromHere, { icon: 'playlist_play' }),
        item('play-next', 'Play Next', h.playNext, { icon: 'queue_play_next', shortcut: 'N' }),
        item('add-to-queue', 'Add to Play Queue', h.addToPlayQueue, { icon: 'playlist_add' }),
        item('start-radio', 'Start Radio', h.startRadio, { icon: 'radio' }),
        downloadChildren.length > 0 && {
            id: 'download',
            label: 'Download',
            icon: 'download',
            shortcut: 'D',
            separatorBefore: true,
            run: h.download,
            children: downloadChildren.length > 1 ? downloadChildren : undefined,
        },
        playlistChildren.length > 0 && { id: 'add-to-playlist', label: 'Add to Playlist', icon: 'playlist_add', separatorBefore: true, children: playlistChildren },
        item('favorite', favorite ? 'Remove from Favorites' : 'Add to Favorites', h.toggleFavorite, {
            icon: favorite ? 'favorite' : 'favorite_border',
            iconFilled: favorite,
            shortcut: 'F',
        }),
        item('go-to-album', 'Go to Album', h.goToAlbum, { icon: 'album', separatorBefore: true }),
        item('go-to-artist', 'Go to Artist', h.goToArtist, { icon: 'person' }),
        has(track, 'spotify') && item('view-spotify', 'View on Spotify', h.viewOnSpotify, { icon: 'open_in_new', separatorBefore: true }),
        has(track, 'qobuz') && item('view-qobuz', 'View on Qobuz', h.viewOnQobuz, { icon: 'open_in_new' }),
        item('track-detail', 'Track Detail', h.trackDetail, { icon: 'right_panel_open', separatorBefore: true }),
        item('show-metadata', 'Show Metadata', h.showMetadata, { icon: 'info' }),
        downloaded && item('show-in-folder', 'Show in Folder', h.showInFolder, { icon: 'folder' }),
        downloaded && item('re-download', 'Re-download', h.reDownload, { icon: 'refresh' }),
        (downloaded || track.downloadStatus === 'failed') && item('delete-audio', 'Delete audio', h.deleteAudio, { icon: 'audiotrack', danger: true }),
        item('remove-from-library', 'Remove from Library', h.removeFromLibrary, { icon: 'delete', danger: true, separatorBefore: true }),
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
        item('play', 'Play Album', h.play, { icon: 'play_arrow' }),
        item('shuffle', 'Shuffle', h.shuffle, { icon: 'shuffle' }),
        item('add-to-queue', 'Add to Play Queue', h.addToPlayQueue, { icon: 'playlist_add' }),
        item('download', 'Download Album', h.download, { icon: 'download', separatorBefore: true }),
        item('favorite', h.isFavorite ? 'Remove from Favorites' : 'Add to Favorites', h.toggleFavorite, { icon: h.isFavorite ? 'favorite' : 'favorite_border', iconFilled: !!h.isFavorite }),
        item('open', 'Open Album', h.open, { icon: 'album', separatorBefore: true }),
        item('go-to-artist', 'Go to Artist', h.goToArtist, { icon: 'person' }),
    ])
}

/** Menú de un artista (tarjeta o fila). */
export function artistMenu(h: CollectionMenuHandlers): MenuItem[] {
    return compact([
        item('play', 'Play All', h.play, { icon: 'play_arrow' }),
        item('shuffle', 'Shuffle', h.shuffle, { icon: 'shuffle' }),
        item('download', 'Download All', h.download, { icon: 'download', separatorBefore: true }),
        item('favorite', h.isFavorite ? 'Remove from Favorites' : 'Add to Favorites', h.toggleFavorite, { icon: h.isFavorite ? 'favorite' : 'favorite_border', iconFilled: !!h.isFavorite }),
        item('open', 'Open Artist', h.open, { icon: 'person', separatorBefore: true }),
    ])
}

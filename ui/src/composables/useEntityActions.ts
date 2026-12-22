/**
 * Manejadores genéricos del menú contextual central (#49).
 *
 * `actions/contextMenu.ts` decide qué acciones hay; aquí vive lo que hace
 * cada una cuando la superficie no aporta la suya: la cola, el mini
 * reproductor o una tarjeta obtienen así el mismo comportamiento que Library
 * sin repetir código.
 */
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { usePlayer, type PlayerTrack } from './usePlayer'
import { useToast } from './useToast'
import * as libraryApi from '@/api/library'
import { playlistsApi } from '@/api/playlists'
import { enqueueDownloads } from '@/api/downloadEnqueue'
import { openExternal } from '@/utils/openExternal'
import type { TrackMenuHandlers, TrackMenuSubject } from '@/actions/contextMenu'

const playlistCache = ref<Array<{ id: number; name: string }> | null>(null)
let playlistLoad: Promise<void> | null = null

function loadPlaylistsOnce(): Promise<void> {
    if (playlistCache.value || playlistLoad) return playlistLoad ?? Promise.resolve()
    playlistLoad = libraryApi.getPlaylists()
        .then(list => { playlistCache.value = list.map(p => ({ id: p.id, name: p.name })) })
        .catch(() => { playlistCache.value = [] })
        .finally(() => { playlistLoad = null })
    return playlistLoad
}

function toPlayerTrack(t: TrackMenuSubject): PlayerTrack {
    return { id: t.id, title: t.title, artist: t.artist ?? '', album: t.album ?? null, coverUrl: t.coverUrl ?? null }
}

export function useEntityActions() {
    const player = usePlayer()
    const router = useRouter()
    const toast = useToast()

    async function goTo(trackId: number, kind: 'album' | 'artist', before?: () => void) {
        const meta = await libraryApi.getTrackMetadata(trackId).catch(() => null)
        const id = kind === 'album' ? meta?.album_id : meta?.artist_id
        if (!id) {
            toast.warning(kind === 'album' ? 'No album for this track' : 'No artist for this track')
            return
        }
        before?.()
        void router.push({ name: kind === 'album' ? 'AlbumDetail' : 'ArtistDetail', params: { id: String(id) } })
    }

    async function download(trackId: number, extra: Record<string, unknown> = {}) {
        try {
            const res = await enqueueDownloads({ target: 'tracks', trackIds: [trackId], allowFallback: true, ...extra })
            if (res.enqueued > 0) toast.success('Queued for download')
            else toast.info('Not queued', res.skipReasons[0] ?? 'Already downloaded or queued.')
        } catch (err) {
            toast.error('Could not queue the download', String(err))
        }
    }

    async function addToPlaylist(trackId: number, playlistId: number) {
        try {
            const summary = await libraryApi.runLibraryAction({ mode: 'ids', ids: [trackId] }, { action: 'add_to_playlist', playlistId })
            if (summary.succeeded > 0) toast.success('Added to playlist')
            else toast.info('Already in that playlist')
        } catch (err) {
            toast.error('Could not add to the playlist', String(err))
        }
    }

    /**
     * Manejadores por defecto para una pista. `before` se llama antes de
     * navegar (p. ej. cerrar el reproductor completo).
     */
    function trackHandlers(track: TrackMenuSubject, options: { before?: () => void } = {}): TrackMenuHandlers {
        void loadPlaylistsOnce()
        const pt = toPlayerTrack(track)
        return {
            playNow: () => player.play?.(pt),
            playNext: () => player.playNext?.(pt),
            addToQueue: () => player.enqueue?.(pt),
            download: () => download(track.id),
            downloadFrom: (service, quality) => download(track.id, {
                serviceName: service,
                qualityPreference: service === 'tidal' ? (quality ?? 'HI_RES_LOSSLESS') : service === 'qobuz' ? 'hires' : 'lossless',
                allowFallback: false,
            }),
            playlists: playlistCache.value ?? [],
            addToPlaylist: (playlistId) => addToPlaylist(track.id, playlistId),
            newPlaylist: async () => {
                try {
                    const playlist = await playlistsApi.createPlaylist({ name: 'New Playlist' })
                    playlistCache.value = null
                    await addToPlaylist(track.id, playlist.id)
                } catch (err) {
                    toast.error('Could not create the playlist', String(err))
                }
            },
            toggleFavorite: async () => {
                try {
                    const on = await libraryApi.toggleTrackFavorite(track.id)
                    toast.success(on ? 'Added to local favorites' : 'Removed from local favorites', `"${track.title}"`)
                } catch (err) {
                    toast.error('Failed to update local favorite', String(err))
                }
            },
            goToAlbum: () => goTo(track.id, 'album', options.before),
            goToArtist: () => goTo(track.id, 'artist', options.before),
            viewOnSpotify: () => openExternal(`https://open.spotify.com/search/${encodeURIComponent(`${track.title} ${track.artist ?? ''}`.trim())}`)
                .catch(e => toast.error('Could not open Spotify', String(e))),
            viewOnQobuz: () => openExternal(`https://www.qobuz.com/search?q=${encodeURIComponent(`${track.title} ${track.artist ?? ''}`.trim())}`)
                .catch(e => toast.error('Could not open Qobuz', String(e))),
            showMetadata: () => { options.before?.(); void router.push({ path: '/metadata', query: { trackId: String(track.id) } }) },
            showInFolder: () => libraryApi.showInFolder(track.id).catch(e => toast.error('Cannot show in folder', String(e))),
            reDownload: () => enqueueDownloads({ target: 'redownload', trackIds: [track.id], priority: 50 })
                .then(() => toast.success('Re-download queued'))
                .catch(e => toast.error('Could not re-download', String(e))),
        }
    }

    return { trackHandlers, playlists: playlistCache, loadPlaylists: loadPlaylistsOnce }
}

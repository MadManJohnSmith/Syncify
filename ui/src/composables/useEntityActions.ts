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
import { useToast, prompt } from './useToast'
import * as libraryApi from '@/api/library'
import { playlistsApi } from '@/api/playlists'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import { defaultDownloadQuality } from '@/api/settings'
import { formatUserError } from '@/api/errorCatalog'
import { openExternal } from '@/utils/openExternal'
import type { CollectionMenuHandlers, TrackMenuHandlers, TrackMenuSubject } from '@/actions/contextMenu'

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
            const res = await enqueueDownloads({ target: 'tracks', trackIds: [trackId], qualityPreference: await defaultDownloadQuality(), allowFallback: true, ...extra })
            if (res.enqueued > 0) toast.success('Queued for download')
            else toast.info('Not queued', res.skipReasons[0] ?? 'Already downloaded or queued.')
        } catch (err) {
            toast.error('Could not queue the download', formatUserError(err))
        }
    }

    async function addToPlaylist(trackId: number, playlistId: number) {
        try {
            const summary = await libraryApi.runLibraryAction({ mode: 'ids', ids: [trackId] }, { action: 'add_to_playlist', playlistId })
            if (summary.succeeded > 0) toast.success('Added to playlist')
            else toast.info('Already in that playlist')
        } catch (err) {
            toast.error('Could not add to the playlist', formatUserError(err))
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
            addToPlayQueue: () => player.enqueue?.(pt),
            // Un ítem de proveedor (id 0) no puede ser semilla de la biblioteca.
            startRadio: track.id > 0 ? async () => {
                try {
                    if (!(await player.startRadio?.(pt))) toast.info('No radio yet', 'No other playable tracks to follow this one.')
                } catch (err) {
                    toast.error('Could not start the radio', formatUserError(err))
                }
            } : undefined,
            download: () => download(track.id),
            downloadFrom: (service, quality) => download(track.id, {
                serviceName: service,
                qualityPreference: service === 'tidal' ? (quality ?? 'HI_RES_LOSSLESS') : service === 'qobuz' ? 'hires' : 'lossless',
                allowFallback: false,
            }),
            playlists: playlistCache.value ?? [],
            addToPlaylist: (playlistId) => addToPlaylist(track.id, playlistId),
            newPlaylist: async () => {
                // C-07: pide el nombre; cancelar no crea nada.
                const raw = await prompt('Name the new playlist', { title: 'New Playlist', defaultValue: 'New Playlist', confirmLabel: 'Create' })
                const name = raw?.trim()
                if (!name) return
                try {
                    const playlist = await playlistsApi.createPlaylist({ name })
                    playlistCache.value = null
                    await addToPlaylist(track.id, playlist.id)
                } catch (err) {
                    toast.error('Could not create the playlist', formatUserError(err))
                }
            },
            toggleFavorite: async () => {
                try {
                    const on = await libraryApi.toggleTrackFavorite(track.id)
                    toast.success(on ? 'Added to local favorites' : 'Removed from local favorites', `"${track.title}"`)
                } catch (err) {
                    toast.error('Failed to update local favorite', formatUserError(err))
                }
            },
            goToAlbum: () => goTo(track.id, 'album', options.before),
            goToArtist: () => goTo(track.id, 'artist', options.before),
            viewOnSpotify: () => openExternal(`https://open.spotify.com/search/${encodeURIComponent(`${track.title} ${track.artist ?? ''}`.trim())}`)
                .catch(e => toast.error('Could not open Spotify', formatUserError(e))),
            viewOnQobuz: () => openExternal(`https://www.qobuz.com/search?q=${encodeURIComponent(`${track.title} ${track.artist ?? ''}`.trim())}`)
                .catch(e => toast.error('Could not open Qobuz', formatUserError(e))),
            showMetadata: () => { options.before?.(); void router.push({ path: '/metadata', query: { trackId: String(track.id) } }) },
            showInFolder: () => libraryApi.showInFolder(track.id).catch(e => toast.error('Cannot show in folder', formatUserError(e))),
            reDownload: () => enqueueDownloads({ target: 'redownload', trackIds: [track.id], priority: 50 })
                .then(() => toast.success('Re-download queued'))
                .catch(e => toast.error('Could not re-download', formatUserError(e))),
        }
    }

    function shuffled<T>(items: T[]): T[] {
        const out = [...items]
        for (let i = out.length - 1; i > 0; i--) {
            const j = Math.floor(Math.random() * (i + 1));
            [out[i], out[j]] = [out[j], out[i]]
        }
        return out
    }

    async function albumTracks(albumId: number): Promise<PlayerTrack[]> {
        const album = await libraryApi.getAlbum(albumId)
        const cover = album.cover_art_url || null
        return (album.tracks ?? []).map(t => ({
            id: t.id,
            title: t.title,
            artist: album.artist_name || '',
            album: album.title || null,
            coverUrl: cover,
        }))
    }

    async function artistTracks(artistId: number, artistName: string): Promise<PlayerTrack[]> {
        const out: PlayerTrack[] = []
        let offset = 0
        for (;;) {
            const page = await libraryApi.queryLibraryArtistTracks({ artistId, offset, limit: 500 })
            out.push(...page.tracks.map(t => ({ id: t.id, title: t.title, artist: artistName, album: t.album ?? null, coverUrl: null })))
            if (!page.hasMore || page.tracks.length === 0) break
            offset += page.tracks.length
        }
        return out
    }

    async function playTracks(load: () => Promise<PlayerTrack[]>, mode: 'play' | 'shuffle' | 'queue') {
        try {
            const tracks = await load()
            if (tracks.length === 0) {
                toast.warning('No tracks to play')
                return
            }
            if (mode === 'queue') {
                for (const t of tracks) await player.enqueue?.(t)
                toast.success('Added to Play Queue', `${tracks.length} tracks`)
                return
            }
            await player.playFrom?.(mode === 'shuffle' ? shuffled(tracks) : tracks)
        } catch (err) {
            toast.error('Playback error', formatUserError(err))
        }
    }

    async function downloadTracks(load: () => Promise<PlayerTrack[]>, jobKind: 'album' | 'artist') {
        try {
            const tracks = await load()
            if (tracks.length === 0) return
            const res = await enqueueDownloads({ target: 'tracks', trackIds: tracks.map(t => t.id), qualityPreference: await defaultDownloadQuality(), allowFallback: true, jobKind })
            const refusal = enqueueRefusal(res)
            if (refusal) toast.warning('Nothing queued', refusal)
            else toast.success('Queued for download', `${res.enqueued} of ${tracks.length} tracks`)
        } catch (err) {
            toast.error('Could not queue the download', formatUserError(err))
        }
    }

    function albumHandlers(album: { id: number; artistId?: number | null }): CollectionMenuHandlers {
        const load = () => albumTracks(album.id)
        return {
            play: () => playTracks(load, 'play'),
            shuffle: () => playTracks(load, 'shuffle'),
            addToPlayQueue: () => playTracks(load, 'queue'),
            download: () => downloadTracks(load, 'album'),
            open: () => router.push({ name: 'AlbumDetail', params: { id: String(album.id) } }),
            goToArtist: album.artistId ? () => router.push({ name: 'ArtistDetail', params: { id: String(album.artistId) } }) : undefined,
            toggleFavorite: () => libraryApi.toggleAlbumFavorite(album.id)
                .then(on => toast.success(on ? 'Album added to favorites' : 'Album removed from favorites'))
                .catch(e => toast.error('Could not update the favorite', formatUserError(e))),
        }
    }

    function artistHandlers(artist: { id: number; name: string }): CollectionMenuHandlers {
        const load = () => artistTracks(artist.id, artist.name)
        return {
            play: () => playTracks(load, 'play'),
            shuffle: () => playTracks(load, 'shuffle'),
            download: () => downloadTracks(load, 'artist'),
            open: () => router.push({ name: 'ArtistDetail', params: { id: String(artist.id) } }),
            toggleFavorite: () => libraryApi.toggleArtistFavorite(artist.id)
                .then(on => toast.success(on ? 'Artist added to favorites' : 'Artist removed from favorites'))
                .catch(e => toast.error('Could not update the favorite', formatUserError(e))),
        }
    }

    return { trackHandlers, albumHandlers, artistHandlers, playlists: playlistCache, loadPlaylists: loadPlaylistsOnce }
}

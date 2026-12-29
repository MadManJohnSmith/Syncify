import { describe, it, expect, vi } from 'vitest'
import { trackMenu, albumMenu, artistMenu, playlistMenu } from '@/actions/contextMenu'

const ids = (items: { id: string }[]) => items.map(i => i.id)

describe('menú contextual central (#49)', () => {
  it('solo muestra las acciones con manejador, en el orden del registro', () => {
    const items = trackMenu({ id: 1, title: 'Song' }, { playNow: () => {}, addToPlayQueue: () => {}, showMetadata: () => {} })
    expect(ids(items)).toEqual(['play-now', 'add-to-queue', 'show-metadata'])
  })

  it('usa iconos distintos para la cola y playlist y mayúsculas unificadas (X-79, C-38b)', () => {
    const items = trackMenu(
      { id: 1, title: 'Song' },
      {
        playNow: () => {},
        playFromHere: () => {},
        addToPlayQueue: () => {},
        newPlaylist: () => {},
        removeFromLibrary: () => {},
      },
    )
    const byId = Object.fromEntries(items.map(i => [i.id, i]))
    expect(byId['add-to-queue'].icon).toBe('queue')
    expect(byId['add-to-playlist'].icon).toBe('playlist_add')
    expect(byId['play-now'].label).toBe('Play now')
    expect(byId['play-from-here'].label).toBe('Play from here')
    expect(byId['add-to-queue'].label).toBe('Add to play queue')
    expect(byId['add-to-playlist'].label).toBe('Add to playlist')
    expect(byId['remove-from-library'].label).toBe('Remove from library')
  })

  it('las acciones de archivo dependen del estado de descarga', () => {
    const h = { showInFolder: () => {}, reDownload: () => {}, deleteAudio: () => {} }
    expect(ids(trackMenu({ id: 1, title: 'S', downloadStatus: 'not_downloaded' }, h))).toEqual([])
    expect(ids(trackMenu({ id: 1, title: 'S', downloadStatus: 'downloaded' }, h))).toEqual(['show-in-folder', 're-download', 'delete-audio'])
    expect(ids(trackMenu({ id: 1, title: 'S', downloadStatus: 'failed' }, h))).toEqual(['delete-audio'])
  })

  it('el submenú de descarga ofrece solo los servicios de la pista', () => {
    const downloadFrom = vi.fn()
    const [download] = trackMenu({ id: 1, title: 'S', services: ['Tidal'] }, { download: () => {}, downloadFrom })
    expect(ids(download.children!)).toEqual(['download-best', 'download-tidal'])
    download.children![1].children![1].run!()
    expect(downloadFrom).toHaveBeenCalledWith('tidal', 'LOSSLESS')
  })

  it('las acciones propias de la superficie van al principio y al final', () => {
    const items = trackMenu({ id: 1, title: 'S' }, {
      playNow: () => {},
      leading: [{ id: 'lead', label: 'Lead' }],
      trailing: [{ id: 'tail', label: 'Tail' }],
    })
    expect(ids(items)).toEqual(['lead', 'play-now', 'tail'])
  })

  it('álbum, artista y playlist tienen su propio menú', () => {
    const albums = albumMenu({ play: () => {}, open: () => {} })
    expect(ids(albums)).toEqual(['play', 'open'])
    expect(albums[0].label).toBe('Play album')
    const artists = artistMenu({ play: () => {}, shuffle: () => {}, download: () => {} })
    expect(ids(artists)).toEqual(['play', 'shuffle', 'download'])
    expect(artists[0].label).toBe('Play all')

    const onRemove = vi.fn()
    const pl = playlistMenu({ play: () => {}, open: () => {}, rename: () => {}, canRename: false, remove: onRemove })
    expect(ids(pl)).toEqual(['play', 'open', 'rename', 'delete'])
    expect(pl[2].disabled).toBe(true)
    expect(pl[3].danger).toBe(true)
    pl[3].run?.()
    expect(onRemove).toHaveBeenCalledTimes(1)

    const onExport = vi.fn()
    const toolsPl = playlistMenu({
      play: () => {},
      clone: () => {},
      merge: () => {},
      split: () => {},
      canSplit: false,
      exportList: onExport,
    })
    expect(ids(toolsPl)).toEqual(['play', 'clone', 'merge', 'split', 'export'])
    expect(toolsPl[3].disabled).toBe(true)
    expect(toolsPl[4].label).toBe('Export track list…')
    toolsPl[4].run?.()
    expect(onExport).toHaveBeenCalledTimes(1)
  })

    it('C-39: álbum y artista dicen lo que hará el corazón', () => {
        const label = (menu: ReturnType<typeof albumMenu>) => menu.find((i) => i.id === 'favorite')?.label
        for (const menu of [albumMenu, artistMenu]) {
            expect(label(menu({ toggleFavorite: () => {}, isFavorite: true }))).toBe('Remove from favorites')
            expect(label(menu({ toggleFavorite: () => {}, isFavorite: false }))).toBe('Add to favorites')
        }
    })

    it('omite los atajos de teclado por defecto y los añade solo con showShortcuts: true', () => {
        const handlers = {
            playNow: () => {},
            playFromHere: () => {},
            playNext: () => {},
            addToPlayQueue: () => {},
            download: () => {},
            toggleFavorite: () => {},
        }

        const defaultItems = trackMenu({ id: 1, title: 'Song' }, handlers)
        expect(defaultItems.filter(i => 'shortcut' in i || i.shortcut !== undefined)).toEqual([])

        const disabledItems = trackMenu({ id: 1, title: 'Song' }, { ...handlers, showShortcuts: false })
        expect(disabledItems.filter(i => 'shortcut' in i || i.shortcut !== undefined)).toEqual([])

        const shortcutItems = trackMenu({ id: 1, title: 'Song' }, { ...handlers, showShortcuts: true })
        const byId = Object.fromEntries(shortcutItems.map(i => [i.id, i]))
        expect(byId['play-now'].shortcut).toBe('Space')
        expect(byId['play-next'].shortcut).toBe('N')
        expect(byId['download'].shortcut).toBe('D')
        expect(byId['favorite'].shortcut).toBe('F')
        expect(byId['play-from-here'].shortcut).toBeUndefined()
        expect(byId['add-to-queue'].shortcut).toBeUndefined()
    })

})

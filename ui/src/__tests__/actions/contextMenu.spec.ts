import { describe, it, expect, vi } from 'vitest'
import { trackMenu, albumMenu, artistMenu } from '@/actions/contextMenu'

const ids = (items: { id: string }[]) => items.map(i => i.id)

describe('menú contextual central (#49)', () => {
  it('solo muestra las acciones con manejador, en el orden del registro', () => {
    const items = trackMenu({ id: 1, title: 'Song' }, { playNow: () => {}, addToPlayQueue: () => {}, showMetadata: () => {} })
    expect(ids(items)).toEqual(['play-now', 'add-to-queue', 'show-metadata'])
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

  it('álbum y artista tienen su propio menú', () => {
    expect(ids(albumMenu({ play: () => {}, open: () => {} }))).toEqual(['play', 'open'])
    expect(ids(artistMenu({ play: () => {}, shuffle: () => {}, download: () => {} }))).toEqual(['play', 'shuffle', 'download'])
  })

    it('C-39: álbum y artista dicen lo que hará el corazón', () => {
        const label = (menu: ReturnType<typeof albumMenu>) => menu.find((i) => i.id === 'favorite')?.label
        for (const menu of [albumMenu, artistMenu]) {
            expect(label(menu({ toggleFavorite: () => {}, isFavorite: true }))).toBe('Remove from Favorites')
            expect(label(menu({ toggleFavorite: () => {}, isFavorite: false }))).toBe('Add to Favorites')
        }
    })

})

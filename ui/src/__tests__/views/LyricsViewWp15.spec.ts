/**
 * WP-15 (QA de cierre de beta): selección, guardado, recarga de la lista y
 * búsqueda de la pestaña Lyrics.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import LyricsView from '@/views/LyricsView.vue'
import { useDialog } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'
import type { LibraryTrack, Lyrics } from '@/api/types'

function track(id: number, over: Partial<LibraryTrack> = {}): LibraryTrack {
  return {
    id, title: `Track ${id}`, artist_name: 'Artist', artist_id: null, album_name: 'Album', album_id: null,
    duration_ms: 180000, isrc: null, services: '', quality: '', download_status: 'downloaded', metadata_score: 80,
    lyrics_type: 'none', cover_art_url: null, track_number: null, disc_number: null, genre: null, bpm: null,
    musical_key: null, release_year: null, explicit: null, file_path: `/music/${id}.flac`, musicbrainz_id: null,
    ...over,
  }
}

function lyrics(trackId: number, over: Partial<Lyrics> = {}): Lyrics {
  return {
    id: trackId * 10, track_id: trackId, format: 'lrc', sync_level: 'line', source: 'lrclib',
    content: `[00:01.00]Line of ${trackId}`, language: null, embedded_in_file: false, created_at: '', ...over,
  }
}

type Args = Record<string, unknown> | undefined
let library: LibraryTrack[]
let saves: Array<Record<string, unknown>>
let getLyrics: (id: number) => unknown

function backend(extra: (cmd: string, args: Args) => unknown = () => undefined) {
  mockInvoke((cmd, args) => {
    const custom = extra(cmd, args)
    if (custom !== undefined) return custom
    const offset = (args?.offset as number) ?? 0
    const limit = (args?.limit as number) ?? 500
    if (cmd === 'get_library') return { tracks: library.slice(offset, offset + limit), total: library.length }
    if (cmd === 'get_lyrics') return getLyrics(args?.trackId as number)
    if (cmd === 'save_lyrics') {
      const params = args?.params as Record<string, unknown>
      saves.push(params)
      return lyrics(params.trackId as number, {
        content: params.content as string,
        format: params.format as Lyrics['format'],
        sync_level: params.syncLevel as Lyrics['sync_level'],
      })
    }
    if (cmd === 'get_lyrics_stats') return { total_tracks: library.length, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 }
    if (cmd === 'get_lyrics_providers' || cmd === 'get_lyrics_versions') return []
    return null
  })
}

async function open(): Promise<VueWrapper> {
  const wrapper = mount(LyricsView, { global: { stubs: { teleport: true } } })
  await flushPromises()
  return wrapper
}

const rows = (wrapper: VueWrapper) => wrapper.findAll('.lyrics-track-list .cursor-pointer')
async function select(wrapper: VueWrapper, index: number) {
  await rows(wrapper)[index].trigger('click')
  await flushPromises()
}
const button = (wrapper: VueWrapper, label: string) =>
  wrapper.findAll('button').find(b => b.text().trim().endsWith(label))!
const synced = (wrapper: VueWrapper) => wrapper.findAll('.synced-line p').map(p => p.text())

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  document.body.innerHTML = ''
  library = [track(1), track(2)]
  saves = []
  getLyrics = id => lyrics(id)
})

describe('WP-15 Lyrics', () => {
  // La fila dice «plain» pero la versión activa es TTML sincronizado.
  it('PL-37: paints what the loaded version holds, not the row type', async () => {
    library = [track(1, { lyrics_type: 'plain' })]
    getLyrics = id => lyrics(id, {
      format: 'ttml',
      content: '<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="00:00:01.000" end="00:00:02.000">From TTML</p></div></body></tt>',
    })
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    expect(synced(wrapper)).toEqual(['From TTML'])
  })

  it('PL-38: a slow answer for the previous track neither shows nor saves on the new one', async () => {
    let release: (value: Lyrics) => void = () => {}
    getLyrics = id => (id === 1 ? new Promise<Lyrics>(resolve => { release = resolve }) : lyrics(id))
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await select(wrapper, 1)
    release(lyrics(1))
    await flushPromises()
    expect(synced(wrapper)).toEqual(['Line of 2'])

    await wrapper.find('button[title="Edit"]').trigger('click')
    await button(wrapper, 'Save Changes').trigger('click')
    await flushPromises()
    expect(saves).toHaveLength(1)
    expect(saves[0]).toMatchObject({ trackId: 2, content: '[00:01.00]Line of 2' })
  })

  it('PL-39: saving plain text over a synced version stores it as plain and manual', async () => {
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await wrapper.find('button[title="Edit"]').trigger('click')
    await button(wrapper, 'LRC Text').trigger('click')
    await wrapper.find('textarea').setValue('just words')
    await button(wrapper, 'Save Changes').trigger('click')
    await flushPromises()
    expect(saves[0]).toMatchObject({ format: 'plain', syncLevel: 'none', source: 'manual' })
  })

  it('PL-39: a visual edit keeps the headers and the stanza breaks', async () => {
    getLyrics = id => lyrics(id, { content: '[ar:Someone]\n[00:01.00]One\n\n[00:05.00]Two' })
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await wrapper.find('button[title="Edit"]').trigger('click')
    await wrapper.findAll('input[placeholder="Verse text..."]')[0].setValue('Uno')
    await button(wrapper, 'Save Changes').trigger('click')
    await flushPromises()
    expect(saves[0].content).toBe('[ar:Someone]\n[00:01.00] Uno\n\n[00:05.00] Two')
  })

  it('PL-39: Ctrl+S saves a time still being typed', async () => {
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await wrapper.find('button[title="Edit"]').trigger('click')
    const time = wrapper.find('input[placeholder="00:00.00"]')
    // Solo `input`: el campo sigue con el foco y no hay `change`.
    ;(time.element as HTMLInputElement).value = '00:09.00'
    await time.trigger('input')
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 's', ctrlKey: true }))
    await flushPromises()
    expect(saves[0]).toMatchObject({ content: '[00:09.00] Line of 1', source: 'manual' })
  })

  it('PL-40: a visual edit keeps unmarked lines and section markers', async () => {
    getLyrics = id => lyrics(id, { content: '[00:01.00]One\n[Chorus: All]\nunmarked words\n[00:05.00]Two' })
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await wrapper.find('button[title="Edit"]').trigger('click')
    await wrapper.findAll('input[placeholder="Verse text..."]')[0].setValue('Uno')
    await button(wrapper, 'Save Changes').trigger('click')
    await flushPromises()
    expect(saves[0].content).toBe('[00:01.00] Uno\n[Chorus: All]\nunmarked words\n[00:05.00] Two')
  })

  it('PL-40: the sync editor keeps unmarked lines and moves word timings with their line', async () => {
    getLyrics = id => lyrics(id, {
      sync_level: 'word',
      content: '[00:01.00]<00:01.00>hold <00:01.50>on\n[00:05.00]<00:05.00>again',
    })
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await wrapper.find('button[title="Edit"]').trigger('click')
    await button(wrapper, 'Sync Timestamps').trigger('click')
    await wrapper.find('.sync-editor input[type="number"]').setValue('1')
    await button(wrapper, 'Shift all').trigger('click')
    await wrapper.findAll('button[title="Remove timestamp"]')[1].trigger('click')
    await button(wrapper, 'Save & Close').trigger('click')
    await flushPromises()
    expect(saves[0]).toMatchObject({
      content: '[00:02.00]<00:02.00>hold <00:02.50>on\nagain',
      syncLevel: 'word',
    })
  })

  it('PL-45: a selected row beyond the first page survives the reload after a save', async () => {
    library = Array.from({ length: 501 }, (_, i) => track(i + 1))
    backend()
    const wrapper = mount(LyricsView, { global: { stubs: { teleport: true } } })
    await flushPromises()
    const list = wrapper.find('.lyrics-track-list .custom-scrollbar').element as HTMLElement
    Object.defineProperties(list, { clientHeight: { value: 520 }, scrollHeight: { value: 32100 } })
    // Dos pasadas: la primera pide la segunda página, la segunda la pinta.
    for (let pass = 0; pass < 2; pass++) {
      list.scrollTop = 31600
      await wrapper.find('.lyrics-track-list .custom-scrollbar').trigger('scroll')
      await flushPromises()
    }
    await rows(wrapper)[rows(wrapper).length - 1].trigger('click')
    await flushPromises()
    await wrapper.find('button[title="Edit"]').trigger('click')
    await button(wrapper, 'Save Changes').trigger('click')
    await flushPromises()
    expect(wrapper.find('.viewer-header h2').text()).toBe('Track 501')
  })

  it('X-10 and X-11: server hits are kept, and an empty search is not an empty library', async () => {
    vi.useFakeTimers()
    let hits: LibraryTrack[] = [track(7, { title: 'Déjà vu', album_name: 'Deja Album' })]
    backend(cmd => (cmd === 'query_library' ? { tracks: hits, total: hits.length, counts: {} } : undefined))
    const wrapper = await open()
    const search = async (text: string) => {
      await wrapper.find('input[aria-label="Search tracks: title, artist or album"]').setValue(text)
      await vi.advanceTimersByTimeAsync(300)
      await flushPromises()
    }
    await search('deja')
    expect(rows(wrapper)).toHaveLength(1)
    hits = []
    await search('zzzz')
    expect(wrapper.find('.lyrics-track-list .empty-title').text()).toBe('No results for this filter.')
    vi.useRealTimers()
  })

  // ADR-0031. Letra inventada.
  it('a picked result searches by the track, keeps its voices and shows its credit', async () => {
    const ttml = '<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><head><metadata><syncify:credit xmlns:syncify="urn:syncify:lyrics" source="Unison" url="https://example.test/song/1"/></metadata></head><body><div><p begin="1" end="2">Paper boats<span ttm:role="x-bg">drift</span></p></div></body></tt>'
    const searches: Args[] = []
    getLyrics = id => lyrics(id, { vocal_ttml: ttml })
    backend((cmd, args) => {
      if (cmd !== 'search_lyrics') return undefined
      searches.push(args)
      return [{ source: 'Unison', title: 'Track 1', artist: 'Artist', synced_lyrics: '[00:01.00]Paper boats (drift)', sync_type: 'LINE_SYNCED', vocal_ttml: ttml }]
    })
    const wrapper = await open()
    await select(wrapper, 0)
    expect(synced(wrapper)).toEqual(['Paper boats (drift)'])
    expect(wrapper.find('[data-testid="synced-lyrics-container"] [data-testid="lyrics-credit"]').exists()).toBe(true)

    await wrapper.find('button[title="Search for lyrics online"]').trigger('click')
    await flushPromises()
    expect(searches[0]).toMatchObject({ trackId: 1 })
    expect(wrapper.find('.lyrics-result [data-testid="lyrics-credit"]').exists()).toBe(true)
    await button(wrapper, 'Use This').trigger('click')
    await flushPromises()
    expect(saves[0]).toMatchObject({ content: '[00:01.00]Paper boats (drift)', source: 'Unison', vocalTtml: ttml })
  })

  it('PL-61: an instrumental is named as such', async () => {
    getLyrics = id => lyrics(id, { format: 'instrumental', sync_level: 'none', content: '' })
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    expect(wrapper.find('[data-testid="lyrics-instrumental"] h3').text()).toBe('Instrumental')
    expect(wrapper.find('[data-testid="active-lyrics-type"]').attributes('data-lyrics-type')).toBe('instrumental')
  })

  it('guards dirty lyrics edits on track switch and cancel, ignores active-row re-click, and resets on save', async () => {
    const { activeDialog, dialogQueue, resolveDialog } = useDialog()
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await wrapper.find('button[title="Edit"]').trigger('click')
    await button(wrapper, 'LRC Text').trigger('click')
    expect(wrapper.find('[data-testid="lyrics-unsaved-indicator"]').exists()).toBe(false)

    await wrapper.find('textarea').setValue('[00:01.00]Edited line')
    await flushPromises()
    expect(wrapper.find('[data-testid="lyrics-unsaved-indicator"]').exists()).toBe(true)

    // Clicking the already selected track while editing is ignored without wiping edits
    await select(wrapper, 0)
    expect(dialogQueue.value).toHaveLength(0)
    expect((wrapper.find('textarea').element as HTMLTextAreaElement).value).toBe('[00:01.00]Edited line')

    // Clicking another track prompts; keeping editing preserves edits on Track 1
    await select(wrapper, 1)
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog(null)
    await flushPromises()
    expect(wrapper.find('.viewer-header h2').text()).toBe('Track 1')
    expect((wrapper.find('textarea').element as HTMLTextAreaElement).value).toBe('[00:01.00]Edited line')

    // Cancel button prompts when dirty; keeping editing stays in editor
    await button(wrapper, 'Cancel').trigger('click')
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog(null)
    await flushPromises()
    expect(wrapper.find('textarea').exists()).toBe(true)

    // Saving resets dirty state so switching tracks afterwards proceeds without a prompt
    await button(wrapper, 'Save Changes').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="lyrics-unsaved-indicator"]').exists()).toBe(false)

    await select(wrapper, 1)
    expect(dialogQueue.value).toHaveLength(0)
    expect(wrapper.find('.viewer-header h2').text()).toBe('Track 2')
  })

  it('guards Advanced Sync Editor Cancel when timestamps changed', async () => {
    const { activeDialog, dialogQueue, resolveDialog } = useDialog()
    getLyrics = id => lyrics(id, { content: '[00:01.00]First line' })
    backend()
    const wrapper = await open()
    await select(wrapper, 0)
    await wrapper.find('button[title="Edit"]').trigger('click')
    await button(wrapper, 'Sync Timestamps').trigger('click')
    await flushPromises()

    expect(wrapper.find('.sync-editor').exists()).toBe(true)
    expect(wrapper.find('[data-testid="sync-unsaved-indicator"]').exists()).toBe(false)

    // Modify timestamp in the sync editor
    const timeInput = wrapper.find('.sync-editor .timestamp-editor input[type="text"]')
    await timeInput.setValue('00:05.50')
    await timeInput.trigger('change')
    await flushPromises()
    expect(wrapper.find('[data-testid="sync-unsaved-indicator"]').exists()).toBe(true)

    // Clicking Cancel prompts; keeping editing keeps sync editor open
    const syncCancel = wrapper.findAll('.sync-editor button').find(b => b.text().trim() === 'Cancel')!
    await syncCancel.trigger('click')
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog(null)
    await flushPromises()
    expect(wrapper.find('.sync-editor').exists()).toBe(true)

    // Confirming discard closes sync editor
    await syncCancel.trigger('click')
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog('confirm')
    await flushPromises()
    expect(wrapper.find('.sync-editor').exists()).toBe(false)
    expect(dialogQueue.value).toHaveLength(0)
  })
})

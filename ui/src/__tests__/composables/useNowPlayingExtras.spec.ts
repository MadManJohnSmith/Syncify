/**
 * Letra y portada animada de lo que suena: se buscan solas aunque la pista no
 * esté descargada, una vez por pista, y la siguiente de la cola se adelanta.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { defineComponent, h, ref } from 'vue'
import { ensureAnimatedCover, ensureLyrics, useNowPlayingPreload, useTrackLyricsLookup } from '@/composables/useNowPlayingExtras'
import { useTrackLyrics } from '@/composables/useTrackLyrics'
import { usePlayer, type PlayerTrack } from '@/composables/usePlayer'
import { mockInvoke } from '../setup'

const LRC = '[00:01.00]First line'
let calls: Array<{ cmd: string; args?: Record<string, unknown> }>
let stored: Record<number, string>
/** Letra que las fuentes encuentran, por título. */
let online: Record<string, string>
let nextId = 9000

function track(title: string, over: Partial<PlayerTrack> = {}): PlayerTrack {
  return { id: ++nextId, title, artist: 'Artist', album: 'Album', coverUrl: null, ...over }
}

function callsTo(cmd: string) {
  return calls.filter((call) => call.cmd === cmd)
}

beforeEach(() => {
  calls = []
  stored = {}
  online = {}
  mockInvoke((cmd, args) => {
    calls.push({ cmd, args })
    const id = args?.trackId as number
    if (cmd === 'get_lyrics') {
      return stored[id] ? { id: 1, track_id: id, format: 'lrc', sync_level: 'line', source: 'lrclib', content: stored[id] } : null
    }
    if (cmd === 'get_track_metadata') {
      return { track_id: id, title: `Track ${id}`, artist_name: 'Artist', album_name: 'Album', duration_ms: 181_000, sources: [] }
    }
    if (cmd === 'resolve_track_lyrics') {
      const content = online[args?.title as string]
      if (!content) return { status: 'not_found', provider: '', strategy: '' }
      if (id) stored[id] = content
      return { status: 'resolved', provider: 'lrclib', strategy: 'race', synced_content: content, plain_text: 'First line' }
    }
    if (cmd === 'get_playback_animated_cover') return null
    return null
  })
})

describe('ensureLyrics', () => {
  it('PL-42: releer la misma letra conserva el objeto que ya se pinta', async () => {
    const playing = track('Resume')
    stored[playing.id] = LRC
    const { lyrics } = useTrackLyricsLookup(ref(playing))

    await ensureLyrics(playing)
    const painted = lyrics.value
    await ensureLyrics(playing)

    expect(callsTo('get_lyrics')).toHaveLength(2)
    expect(lyrics.value).toBe(painted)
  })

  it('PL-43: con force busca en las fuentes aunque haya una letra guardada', async () => {
    const playing = track('Refresh')
    stored[playing.id] = LRC
    online[`Track ${playing.id}`] = '[00:02.00]New line'

    await ensureLyrics(playing)
    expect(callsTo('resolve_track_lyrics')).toHaveLength(0)

    await ensureLyrics(playing, true)
    const resolves = callsTo('resolve_track_lyrics')
    expect(resolves).toHaveLength(1)
    expect(resolves[0].args?.force).toBe(true)
  })

  it('busca la letra que no está guardada con la duración de la ficha y sin tocar el archivo', async () => {
    const playing = track('Burn')
    online[`Track ${playing.id}`] = LRC
    const { lyrics, searching } = useTrackLyricsLookup(ref(playing))

    const search = ensureLyrics(playing)
    expect(searching.value).toBe(true)
    await search

    expect(searching.value).toBe(false)
    expect(lyrics.value?.content).toBe(LRC)
    expect(callsTo('resolve_track_lyrics')[0].args).toMatchObject({ trackId: playing.id, durationSec: 181, filePath: null })
  })

  it('no sale a la red si la letra ya está guardada', async () => {
    const playing = track('Stored')
    stored[playing.id] = LRC

    expect((await ensureLyrics(playing))?.content).toBe(LRC)
    expect(callsTo('resolve_track_lyrics')).toHaveLength(0)
  })

  it('dos lectores de la misma pista comparten la búsqueda', async () => {
    const playing = track('Shared')
    await Promise.all([ensureLyrics(playing), ensureLyrics(playing)])
    expect(callsTo('resolve_track_lyrics')).toHaveLength(1)
  })

  it('una pista de proveedor recibe la letra sincronizada de la respuesta', async () => {
    const provider = track('Only streaming', { id: 0 })
    online['Only streaming'] = LRC

    const lyrics = await ensureLyrics(provider)
    expect(lyrics).toMatchObject({ content: LRC, format: 'lrc', source: 'lrclib' })
    await ensureLyrics(provider)
    expect(callsTo('resolve_track_lyrics')).toHaveLength(1)
  })

  it('captures lookup failures in error and clears error on successful retry', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    const playing = track('Outage')
    const trackRef = ref<PlayerTrack | null>(playing)
    const { lyrics, searching, error } = useTrackLyricsLookup(trackRef)
    const active = ref(false)
    const trackLyrics = useTrackLyrics(trackRef, active)

    let failLookup = true
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      if (cmd === 'get_lyrics') return stored[playing.id] ? { id: 1, track_id: playing.id, format: 'lrc', sync_level: 'line', source: 'lrclib', content: stored[playing.id] } : null
      if (cmd === 'get_track_metadata') {
        return { track_id: playing.id, title: playing.title, artist_name: 'Artist', album_name: 'Album', duration_ms: 180_000, sources: [] }
      }
      if (cmd === 'resolve_track_lyrics') {
        if (failLookup) throw new Error('Lyrics provider timed out')
        stored[playing.id] = LRC
        return { status: 'resolved', provider: 'lrclib', strategy: 'race', synced_content: LRC, plain_text: 'First line' }
      }
      return null
    })

    await ensureLyrics(playing)
    expect(searching.value).toBe(false)
    expect(lyrics.value).toBeNull()
    expect(error.value).toBe('Lyrics provider timed out')
    expect(trackLyrics.error.value).toBe('Lyrics provider timed out')

    failLookup = false
    await ensureLyrics(playing, true)
    expect(error.value).toBeNull()
    expect(trackLyrics.error.value).toBeNull()
    expect(lyrics.value?.content).toBe(LRC)
  })

  it('keeps error null when a successful lookup returns no lyrics', async () => {
    const playing = track('InstrumentalWithoutLyrics')
    const { lyrics, error } = useTrackLyricsLookup(ref(playing))

    await ensureLyrics(playing)
    expect(lyrics.value).toBeNull()
    expect(error.value).toBeNull()
  })
})

describe('ensureAnimatedCover', () => {
  it('una portada que falla no rompe el reproductor y se puede volver a pedir', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    const playing = track('Cover', { album: 'Fails once' })
    let attempts = 0
    mockInvoke((cmd) => {
      if (cmd !== 'get_playback_animated_cover') return null
      if (++attempts === 1) throw new Error('offline')
      return '/cache/animated-covers/a/cover.webp'
    })

    expect(await ensureAnimatedCover(playing)).toBeNull()
    expect(await ensureAnimatedCover(playing)).toBe('/cache/animated-covers/a/cover.webp')
  })
})

describe('useNowPlayingPreload', () => {
  const player = usePlayer()
  const Host = defineComponent({ setup() { useNowPlayingPreload(); return () => h('div') } })

  beforeEach(() => vi.useFakeTimers())
  afterEach(() => {
    vi.useRealTimers()
    player.isPlaying.value = false
    player.current.value = null
    player.queue.value = []
  })

  async function settle() {
    await vi.advanceTimersByTimeAsync(300)
    await flushPromises()
  }

  it('prepara lo que suena y luego la siguiente de la cola', async () => {
    const [now, upcoming] = [track('Now'), track('Upcoming')]
    mount(Host)
    player.queue.value = [{ entryId: 'next', trackId: upcoming.id }]
    player.current.value = now
    player.isPlaying.value = true
    await settle()

    expect(callsTo('resolve_track_lyrics').map((call) => call.args?.trackId)).toEqual([now.id, upcoming.id])
    expect(callsTo('get_playback_animated_cover').map((call) => call.args?.trackId)).toEqual([now.id, upcoming.id])
  })

  it('pasar deprisa por varias pistas solo busca la última', async () => {
    const [first, second, last] = [track('First'), track('Second'), track('Last')]
    mount(Host)
    player.isPlaying.value = true
    for (const passing of [first, second, last]) {
      player.current.value = passing
      await vi.advanceTimersByTimeAsync(50)
    }
    await settle()

    expect(callsTo('resolve_track_lyrics').map((call) => call.args?.trackId)).toEqual([last.id])
  })

  it('en pausa no busca nada', async () => {
    mount(Host)
    player.current.value = track('Paused')
    await settle()
    expect(callsTo('get_lyrics')).toHaveLength(0)
  })
})

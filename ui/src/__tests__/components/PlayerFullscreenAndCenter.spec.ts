import { describe, it, expect, vi, beforeEach, beforeAll, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import { createMemoryHistory, createRouter } from 'vue-router'
import StatusBar from '@/components/StatusBar.vue'
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import { usePlayer } from '@/composables/usePlayer'
import { invoke } from '@tauri-apps/api/core'
import { mockInvoke } from '../setup'

beforeAll(() => {
  Object.defineProperty(window.HTMLMediaElement.prototype, 'play', {
    configurable: true,
    value: vi.fn(() => Promise.resolve()),
  })
  Object.defineProperty(window.HTMLMediaElement.prototype, 'pause', {
    configurable: true,
    value: vi.fn(),
  })
  Object.defineProperty(window.HTMLMediaElement.prototype, 'load', {
    configurable: true,
    value: vi.fn(),
  })
})

const sampleTrack = {
  id: 101,
  title: 'Starboy',
  artist: 'The Weeknd',
  album: 'Starboy',
  coverUrl: 'https://example.com/cover.jpg',
}

/**
 * UI-CORR-1 (10-oct-2026): el reproductor de pantalla completa se renderiza
 * ahora con `<Teleport to="body">`, para salir del stacking context del footer
 * `StatusBar` y de su `overflow` (que era lo que lo recortaba). Consecuencia
 * para las pruebas: su DOM vive en `document.body`, NO dentro del `wrapper`,
 * así que `wrapper.find()` no lo ve. Estas consultas al documento son la forma
 * de testearlo.
 */
function docQuery(selector: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(selector)
}

function docQueryAll(selector: string): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>(selector))
}

/** Espera a que Vue pinte el siguiente tick (Teleport incluido). */
async function paint() {
  await flushPromises()
  await nextTick()
}

describe('PL-08, PL-09, PL-10, PL-04, PL-05: Reproductor Completo & StatusBar Center', () => {
  const player = usePlayer()

  beforeEach(() => {
    player.stop()
    player.closeFullscreen()
    mockInvoke((cmd: string, args: any) => {
      if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
      if (cmd === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (cmd === 'get_storage_stats') return { used_bytes: 0, total_bytes: 0, free_bytes: 0, breakdown: [] }
      if (cmd === 'get_service_statuses') return []
      if (cmd === 'get_track_metadata') {
        return {
          track_id: 101,
          title: 'Starboy',
          artist_name: 'The Weeknd',
          album_name: 'Starboy',
          album_id: 55,
          duration_ms: 230000,
          track_number: 1,
          disc_number: 1,
          isrc: 'USUM71607007',
          explicit: true,
          genre: 'R&B',
          bpm: 186,
          musical_key: 'G Minor',
          release_year: 2016,
          musicbrainz_id: 'mb-uuid-1234',
          cover_art_url: 'https://example.com/cover.jpg',
          file_path: '/music/The Weeknd/Starboy/01 - Starboy.flac',
          sources: [
            {
              id: 1,
              trackId: 101,
              serviceId: 1,
              format: 'FLAC',
              bitDepth: 24,
              sampleRate: 96000,
              qualityScore: 98,
              serviceName: 'qobuz',
              available: 1,
              availabilityStatus: 'confirmed',
              availabilityReason: null,
              lastChecked: null,
            },
          ],
        }
      }
      if (cmd === 'get_lyrics') {
        return {
          id: 50,
          track_id: 101,
          format: 'lrc',
          sync_level: 'line',
          source: 'lrclib',
          content: "[00:01.00] I'm tryna put you in the worst mood, ah\n[00:04.50] P1 cleaner than your church shoes, ah\n[00:10.00] Milli point two just to hurt you, ah",
          language: 'en',
        }
      }
      return null
    })
  })



  describe('PL-25: cerrar el reproductor sale de la pantalla completa de la ventana', () => {
    it('la pantalla completa que pidió el reproductor no sobrevive al cierre', async () => {
      let fullscreenElement: Element | null = null
      Object.defineProperty(document, 'fullscreenElement', { configurable: true, get: () => fullscreenElement })
      const exitFullscreen = vi.fn(async () => { fullscreenElement = null })
      Object.defineProperty(document, 'exitFullscreen', { configurable: true, value: exitFullscreen })
      Object.defineProperty(document.documentElement, 'requestFullscreen', {
        configurable: true,
        value: vi.fn(async () => { fullscreenElement = document.documentElement }),
      })

      const wrapper = mount(FullscreenPlayer)
      player.openFullscreen()
      await paint()
      ;(docQuery('button[aria-label="Window fullscreen"]') as HTMLButtonElement).click()
      await paint()
      expect(fullscreenElement).not.toBe(null)

      ;(docQuery('[data-testid="close-fullscreen-player"]') as HTMLButtonElement).click()
      await paint()
      expect(exitFullscreen).toHaveBeenCalledTimes(1)
      expect(fullscreenElement).toBe(null)
      wrapper.unmount()
    })
  })

  describe('PL-25: cerrar mientras aún se entra en pantalla completa', () => {
    it('espera a que termine la entrada y sale igual', async () => {
      let fullscreenElement: Element | null = null
      let finishEntry: () => void = () => {}
      Object.defineProperty(document, 'fullscreenElement', { configurable: true, get: () => fullscreenElement })
      const exitFullscreen = vi.fn(async () => { fullscreenElement = null })
      Object.defineProperty(document, 'exitFullscreen', { configurable: true, value: exitFullscreen })
      Object.defineProperty(document.documentElement, 'requestFullscreen', {
        configurable: true,
        value: vi.fn(() => new Promise<void>(resolve => {
          finishEntry = () => { fullscreenElement = document.documentElement; resolve() }
        })),
      })

      const wrapper = mount(FullscreenPlayer)
      player.openFullscreen()
      await paint()
      ;(docQuery('button[aria-label="Window fullscreen"]') as HTMLButtonElement).click()
      await paint()
      ;(docQuery('[data-testid="close-fullscreen-player"]') as HTMLButtonElement).click()
      await paint()
      finishEntry()
      await paint()
      await paint()
      expect(exitFullscreen).toHaveBeenCalledTimes(1)
      expect(fullscreenElement).toBe(null)
      wrapper.unmount()
    })
  })

  describe('PL-10: Acceso al reproductor grande desde evento de ventana (menú hamburguesa)', () => {
    it('abre el reproductor grande al recibir syncify:open-fullscreen-player', async () => {
      const wrapper = mount(FullscreenPlayer)
      await paint()

      expect(player.isFullscreenOpen.value).toBe(false)
      expect(docQuery('[data-testid="fullscreen-player"]')).toBe(null)

      // Simular evento emitido por App.vue al pulsar "Now Playing" en el drawer
      window.dispatchEvent(new CustomEvent('syncify:open-fullscreen-player'))
      await paint()

      expect(player.isFullscreenOpen.value).toBe(true)
      // UI-CORR-1: va al body (hijo directo), no dentro del wrapper. VTU
      // sustituye <Transition> por su stub, así que el contenedor inmediato es
      // ese stub; lo que importa es que el nodo ya no esté bajo el `wrapper`.
      const teleported = docQuery('[data-testid="fullscreen-player"]')!
      expect(teleported).not.toBe(null)
      expect(wrapper.element.contains(teleported)).toBe(false)
      expect(wrapper.find('[data-testid="fullscreen-player"]').exists()).toBe(false)

      // Cerrar mediante botón cerrar
      const closeBtn = docQuery('[data-testid="close-fullscreen-player"]')!
      closeBtn.click()
      await paint()
      expect(player.isFullscreenOpen.value).toBe(false)
      expect(docQuery('[data-testid="fullscreen-player"]')).toBe(null)

      wrapper.unmount()
    })
  })

  describe('PL-04: Letras sincronizadas, portada animada/HD y metadatos completos', () => {
    it('muestra y resalta letras sincronizadas según la posición y permite buscar con click', async () => {
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.positionSec.value = 5.0
      player.openFullscreen()
      await paint()

      // Pestaña letras activa por defecto
      expect(docQuery('[data-testid="panel-lyrics"]')).not.toBe(null)

      // Las 3 líneas parseadas
      const line0 = docQuery('[data-testid="lyric-line-0"]')
      const line1 = docQuery('[data-testid="lyric-line-1"]')
      const line2 = docQuery('[data-testid="lyric-line-2"]')

      expect(line0).not.toBe(null)
      expect(line1).not.toBe(null)
      expect(line2).not.toBe(null)

      // En pos 5.0, la línea activa es la 1 (starts at 00:04.50)
      expect(line1!.getAttribute('data-state')).toBe('active')
      expect(line0!.getAttribute('data-state')).toBe('past')
      expect(line2!.getAttribute('data-state')).toBe('upcoming')

      // Click en línea 2 para seek
      line2!.click()
      await paint()
      expect(player.positionSec.value).toBe(10)

      wrapper.unmount()
    })
  })


  /**
   * UI-CORR-2 (18-oct-2026): los seis defectos del reproductor grande.
   * El backend resuelve los sidecars contra el sistema de ficheros real
   * (`fetch_track_metadata`) y el webview sólo compone. Estas pruebas fijan el
   * contrato observado: booklet visible, metadata completa, carátula +50% y
   * libre, letras limpias por línea y carátulas animadas (WebP y MP4).
   */
  describe('UI-CORR-2: correcciones del reproductor grande', () => {
    const richMetadata = {
      track_id: 101,
      title: 'Starboy',
      artist_name: 'The Weeknd',
      album_artist: 'The Weeknd',
      album_name: 'Starboy',
      album_id: 55,
      duration_ms: 230000,
      track_number: 1,
      total_tracks: 18,
      disc_number: 1,
      total_discs: 2,
      isrc: 'USUM71607007',
      explicit: true,
      genre: 'R&B',
      bpm: 186,
      musical_key: 'G Minor',
      release_year: 2016,
      release_date: '2016-11-25',
      label: 'XO',
      upc: '0602557234567',
      musicbrainz_id: 'mb-uuid-1234',
      album_musicbrainz_id: 'mb-album-uuid',
      musicbrainz_release_id: 'mb-release-uuid',
      cover_art_url: 'https://example.com/cover.jpg',
      file_path: '/music/The Weeknd/Starboy/01 - Starboy.flac',
      file_format: 'FLAC',
      file_size_bytes: 52_428_800,
      bit_depth: 24,
      sample_rate: 96000,
      downloaded_at: '2026-10-18 10:00:00',
      imported_from: 'tidal',
      downloaded_from: 'qobuz',
      tempo_source: 'analysis',
      tempo_confidence: 0.93,
      file_disambiguator: 'remaster-2016',
      booklet_path: '/music/The Weeknd/Starboy/booklet.pdf',
      animated_cover_path: '/music/The Weeknd/Starboy/cover.animated.webp',
      hd_cover_path: '/music/The Weeknd/Starboy/cover.jpg',
      sources: [
        {
          id: 1,
          trackId: 101,
          serviceId: 1,
          format: 'FLAC',
          bitDepth: 24,
          sampleRate: 96000,
          qualityScore: 98,
          serviceName: 'qobuz',
          available: 1,
          availabilityStatus: 'confirmed',
          availabilityReason: null,
          lastChecked: null,
        },
      ],
    }

    function useRichMetadata(overrides: Record<string, unknown> = {}) {
      mockInvoke((cmd: string) => {
        if (cmd === 'get_track_metadata') return { ...richMetadata, ...overrides }
        if (cmd === 'get_lyrics') {
          return {
            id: 50,
            track_id: 101,
            format: 'lrc',
            sync_level: 'word',
            source: 'lrclib',
            content:
              '[00:01.00]<00:01.00>I <00:01.30>looked <00:01.60>at <00:02.00>you\n[00:04.50]<00:04.50>Same <00:04.90>as <00:05.10>before',
            language: 'en',
          }
        }
        if (cmd === 'read_track_tags') {
          return {
            track_id: 101,
            file_path: richMetadata.file_path,
            file_format: 'FLAC',
            all_tags: {
              ALBUMARTIST: ['The Weeknd'],
              COMPOSER: ['Doc McKinney'],
              REPLAYGAIN_TRACK_GAIN: ['-7.20 dB'],
            },
            has_cover: true,
            cover_mime: 'image/jpeg',
          }
        }
        return null
      })
    }

    it('Stitch 14: etiqueta «Playback Queue (N)» y ninguna píldora encima de la portada (pruebas v0.6.6)', async () => {
      useRichMetadata({ track_number: 3 })
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      expect(docQuery('[data-testid="tab-queue"]')!.textContent).toMatch(/Playback Queue \(\d+\)/)
      expect(docQuery('[data-testid="fullscreen-now-playing-pill"]')).toBe(null)
      wrapper.unmount()
    })

    it('renderiza la carátula animada WebP y la variante MP4 como vídeo', async () => {
      useRichMetadata()
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      const animatedImg = docQuery('[data-testid="animated-cover-img"]')
      expect(animatedImg).not.toBe(null)
      expect(animatedImg!.getAttribute('src')).toContain(
        encodeURIComponent('/music/The Weeknd/Starboy/cover.animated.webp'),
      )
      expect(docQuery('[data-testid="toggle-cover-mode"]')!.textContent).toContain('Animated')
      wrapper.unmount()

      // Variante MP4: video, nunca <img> (un <img> no reproduce vídeo).
      useRichMetadata({ animated_cover_path: '/music/The Weeknd/Starboy/animated_cover.mp4' })
      const wrapper2 = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      const video = docQuery('[data-testid="animated-cover-video"]')
      expect(video).not.toBe(null)
      expect(video!.getAttribute('src')).toContain(
        encodeURIComponent('/music/The Weeknd/Starboy/animated_cover.mp4'),
      )
      expect(docQuery('[data-testid="animated-cover-img"]')).toBe(null)
      wrapper2.unmount()
    })

    it('#864: la portada es el primer hijo de su columna', async () => {
      useRichMetadata()
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      expect(docQuery('[data-testid="fullscreen-cover-container"]')!.previousElementSibling).toBe(null)
      wrapper.unmount()
    })

    describe('selector de portada animada o estática', () => {
      const toggle = () => docQuery('[data-testid="toggle-cover-mode"]')!
      beforeEach(() => localStorage.removeItem('syncify.player.coverMode'))
      afterEach(() => localStorage.removeItem('syncify.player.coverMode'))

      async function open(id = sampleTrack.id) {
        const wrapper = mount(FullscreenPlayer)
        player.current.value = { ...sampleTrack, id }
        player.openFullscreen()
        await paint()
        return wrapper
      }

      it('solo está en la barra superior y cambia la portada visible al momento', async () => {
        useRichMetadata()
        const wrapper = await open()

        expect(docQuery('header [data-testid="toggle-cover-mode"]')).not.toBe(null)
        expect(docQuery('[data-testid="fullscreen-cover-meta-row"] button')).toBe(null)
        expect(toggle().getAttribute('aria-pressed')).toBe('true')

        toggle().click()
        await nextTick()
        expect(docQuery('[data-testid="animated-cover-img"]')).toBe(null)
        expect(docQuery('[data-testid="hd-cover-img"]')).not.toBe(null)
        expect(toggle().getAttribute('aria-pressed')).toBe('false')

        toggle().click()
        await nextTick()
        expect(docQuery('[data-testid="animated-cover-img"]')).not.toBe(null)
        wrapper.unmount()
      })

      it('conserva la elección al cambiar de pista y al volver a montar el reproductor', async () => {
        useRichMetadata()
        const wrapper = await open()
        toggle().click()
        await paint()

        player.current.value = { ...sampleTrack, id: 102 }
        await paint()
        expect(docQuery('[data-testid="animated-cover-img"]')).toBe(null)
        wrapper.unmount()

        const again = await open()
        expect(docQuery('[data-testid="animated-cover-img"]')).toBe(null)
        expect(toggle().getAttribute('aria-pressed')).toBe('false')
        again.unmount()
      })

      it('sin portada animada dice que solo mueve el fondo, y lo mueve', async () => {
        useRichMetadata({ animated_cover_path: null })
        const wrapper = await open()
        const drifting = () => docQuery('.fullscreen-backdrop__img--animated') !== null

        expect(toggle().getAttribute('title')).toContain('no animated cover')
        expect(toggle().textContent).not.toContain('Animated')
        expect(drifting()).toBe(true)
        toggle().click()
        await paint()
        expect(drifting()).toBe(false)
        expect(docQuery('[data-testid="hd-cover-img"]')).not.toBe(null)
        wrapper.unmount()
      })

      it('en ventana estrecha también cambia la portada del dock', async () => {
        const original = window.matchMedia
        Object.defineProperty(window, 'matchMedia', {
          configurable: true,
          writable: true,
          value: (query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() }),
        })
        try {
          useRichMetadata()
          const wrapper = await open()
          const inDock = () => docQuery('[data-testid="fullscreen-dock-track"] [data-testid="animated-cover-img"]')
          expect(inDock()).not.toBe(null)
          toggle().click()
          await nextTick()
          expect(inDock()).toBe(null)
          wrapper.unmount()
        } finally {
          Object.defineProperty(window, 'matchMedia', { configurable: true, writable: true, value: original })
        }
      })
    })

    it('fuera de la escena de letras, la portada y los datos bajan junto a los controles sin tapar la letra', async () => {
      useRichMetadata()
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      const docked = () => docQuery('[data-testid="fullscreen-player"]')!.dataset.docked
      const cover = docQuery('[data-testid="fullscreen-cover-container"]')!
      const lyricsStage = docQuery('[data-testid="panel-lyrics"]')!
      expect(docked()).toBe('false')

      for (const view of ['metadata', 'queue']) {
        docQuery(`[data-testid="tab-${view}"]`)!.click()
        await paint()

        expect(docked()).toBe('true')
        expect(docQuery(`[data-testid="panel-${view}"]`)).not.toBe(null)
        // El mismo nodo: es lo que permite que se deslice en vez de reaparecer.
        expect(docQuery('[data-testid="fullscreen-cover-container"]')).toBe(cover)
        expect(docQuery('[data-testid="panel-lyrics"]')).toBe(lyricsStage)
        expect(docQuery('[data-testid="fullscreen-title"]')!.textContent).toBe(sampleTrack.title)
        expect(docQuery('[data-testid="fullscreen-artist"]')!.textContent).toBe(sampleTrack.artist)
      }

      docQuery('[data-testid="tab-lyrics"]')!.click()
      await paint()
      expect(docked()).toBe('false')
      wrapper.unmount()
    })

    it('el corazón acompaña al título en la misma fila sin añadir un tercer bloque vertical', async () => {
      useRichMetadata()
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      for (const tab of ['lyrics', 'metadata', 'queue']) {
        docQuery(`[data-testid="tab-${tab}"]`)!.click()
        await paint()

        const identity = docQuery('.now-playing-hero__identity')!
        const title = docQuery('[data-testid="fullscreen-title"]')!
        const heart = docQuery('[data-testid="fullscreen-hero"] [data-testid="favorite-button"]')!
        expect(heart).not.toBe(null)
        expect(heart.parentElement).toBe(title.parentElement)
        expect(identity.children).toHaveLength(2)
      }

      wrapper.unmount()
    })

    it('resolvedQueueTrack conserva album/coverUrl hidratados cuando la cola trae null explícito', async () => {
      mockInvoke(async (cmd) => {
        if (cmd === 'get_track_metadata') {
          return {
            id: 42,
            title: 'Hydrated Song',
            artist_name: 'Artist',
            album_name: 'Hydrated Album',
            cover_art_url: 'https://example.com/cover.jpg',
            duration_ms: 215000,
            is_favorite: true,
            explicit: true,
            album_id: 99,
            artist_id: 77,
          }
        }
        return null
      })
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.queue.value = [
        {
          entryId: 'q-42',
          trackId: 42,
          track: {
            id: 42,
            title: 'Hydrated Song',
            artist: 'Artist',
            album: null,
            coverUrl: null,
          },
        },
      ]
      player.openFullscreen()
      await paint()
      docQuery('[data-testid="tab-queue"]')!.click()
      await paint()
      await paint()

      const row = docQuery('[data-testid="queue-row"]')!
      expect(row).not.toBe(null)
      expect(row.textContent).toContain('Hydrated Album')
      expect(row.querySelector('[data-testid="explicit-badge"]')).not.toBe(null)
      wrapper.unmount()
    })

    it('el servicio se identifica con su logo y conserva el nombre accesible', async () => {
      useRichMetadata()
      player.streamQuality.value = {
        serviceName: 'qobuz',
        qualityLabel: 'FLAC 24 bits / 96 kHz',
        qualityTier: 'hires',
        matchMethod: 'direct',
      }
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      const source = docQuery('[data-testid="audio-quality-source"]')!
      expect(source.querySelector('[data-service-logo="qobuz"]')).not.toBe(null)
      expect(source.textContent!.trim()).toBe('')
      expect(source.getAttribute('aria-label')).toBe('Qobuz · Hi-Res')

      player.streamQuality.value = null
      wrapper.unmount()
    })

    it('la letra se pinta sin esperar a la ficha de la pista', async () => {
      const track = { ...sampleTrack, id: 777 }
      mockInvoke((cmd: string) => {
        if (cmd === 'get_track_metadata') return new Promise(() => {})
        if (cmd === 'get_lyrics') return { id: 1, track_id: 777, format: 'lrc', sync_level: 'line', source: 'lrclib', content: '[00:01.00]Ready' }
        return null
      })
      const wrapper = mount(FullscreenPlayer)
      player.current.value = track
      player.openFullscreen()
      await paint()

      expect(docQuery('[data-testid="lyric-line-0"]')!.textContent).toBe('Ready')
      wrapper.unmount()
    })

    it('mientras busca la letra lo dice, y no la da por inexistente', async () => {
      const track = { ...sampleTrack, id: 778 }
      let answer!: (value: unknown) => void
      mockInvoke((cmd: string) => {
        if (cmd === 'get_track_metadata') return { ...richMetadata, track_id: 778 }
        if (cmd === 'resolve_track_lyrics') return new Promise((resolve) => { answer = resolve })
        return null
      })
      const wrapper = mount(FullscreenPlayer)
      player.current.value = track
      player.openFullscreen()
      await paint()
      expect(docQuery('[data-testid="lyrics-searching"]')).not.toBe(null)

      answer({ status: 'not_found', provider: '', strategy: '' })
      await paint()
      expect(docQuery('[data-testid="lyrics-searching"]')).toBe(null)
      wrapper.unmount()
    })

    it('una pista sin descargar muestra la portada animada de la caché de la app', async () => {
      const cached = '/home/u/.cache/com.syncify.app/animated-covers/k/cover.webp'
      mockInvoke((cmd: string) => {
        if (cmd === 'get_track_metadata') return { ...richMetadata, file_path: null, animated_cover_path: null }
        if (cmd === 'get_playback_animated_cover') return cached
        return null
      })
      const wrapper = mount(FullscreenPlayer)
      player.current.value = { ...sampleTrack, id: 779 }
      player.openFullscreen()
      await paint()

      expect(docQuery('[data-testid="animated-cover-img"]')!.getAttribute('src')).toContain(encodeURIComponent(cached))
      wrapper.unmount()
    })

    it('etiqueta la identidad cuando la fuente viene de la cascada (ISRC o metadatos)', async () => {
      useRichMetadata()
      // La pista ya sonaba desde Tidal lossy y la cascada encontró la misma
      // grabación en Qobuz por metadatos: el badge debe decirlo, no ocultarlo.
      player.streamQuality.value = {
        serviceName: 'qobuz',
        qualityLabel: 'FLAC 16 bits / 44.1 kHz',
        qualityTier: 'lossless',
        matchMethod: 'metadata',
      }

      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      const badge = docQuery('[data-testid="audio-quality-badge"]')!
      expect(badge.textContent).toContain('FLAC 16 bits / 44.1 kHz')
      const note = docQuery('[data-testid="audio-quality-match"]')
      expect(note).not.toBe(null)
      expect(note!.textContent).toContain('by metadata')
      expect(badge.getAttribute('title')).toContain('same recording')

      // Sin cascada (fuente directa) no se añade ruido al badge.
      player.streamQuality.value = {
        serviceName: 'qobuz',
        qualityLabel: 'FLAC 24 bits / 96 kHz',
        qualityTier: 'hires',
        matchMethod: 'direct',
      }
      await paint()
      expect(docQuery('[data-testid="audio-quality-match"]')).toBe(null)

      player.streamQuality.value = null
      wrapper.unmount()
    })

    it('renderiza las letras por línea con time tags, sin etiquetas de palabra', async () => {
      useRichMetadata()
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.positionSec.value = 4.6
      player.openFullscreen()
      await paint()

      const line0 = docQuery('[data-testid="lyric-line-0"]')!
      const line1 = docQuery('[data-testid="lyric-line-1"]')!
      expect(line0.textContent).toBe('I looked at you')
      expect(line1.textContent).toBe('Same as before')
      // Ni un `<00:01.00>` visible en el texto.
      expect(line0.textContent).not.toContain('<')
      // La línea activa sigue siendo la 1 (empieza en 00:04.50).
      expect(line1.getAttribute('data-state')).toBe('active')

      wrapper.unmount()
    })

    it('rellena la línea activa palabra a palabra y busca al hacer click en una palabra', async () => {
      useRichMetadata()
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.positionSec.value = 4.6
      player.openFullscreen()
      await paint()

      // #37 (pruebas v0.6.6): sin etiqueta de sincronización encima de la letra;
      // los timings de palabra se ven en la propia letra.
      expect(docQuery('[data-testid="lyrics-sync-badge"]')).toBe(null)

      // La línea 1 arranca en 4.50: "Same" (4.50) · "as" (4.90) · "before" (5.10).
      const same = docQuery('[data-testid="lyric-word-1-0"]')!
      const asWord = docQuery('[data-testid="lyric-word-1-1"]')!
      const before = docQuery('[data-testid="lyric-word-1-2"]')!
      expect(same.getAttribute('data-word-start')).toBe('4.5')
      expect(asWord.getAttribute('data-word-start')).toBe('4.9')

      // En 4.6 la palabra activa es "Same" y va por el 25% de su relleno.
      expect(same.classList.contains('karaoke-word--active')).toBe(true)
      expect((same as HTMLElement).style.getPropertyValue('--word-fill')).toBe('25%')
      expect(asWord.classList.contains('karaoke-word--pending')).toBe(true)
      expect(before.classList.contains('karaoke-word--pending')).toBe(true)

      // Las palabras ya cantadas de la línea activa quedan en acento pleno.
      expect(same.textContent).toBe('Same ')

      // Click en una palabra: busca SU instante (4.90), no el de la línea (4.50).
      asWord.click()
      await paint()
      expect(player.positionSec.value).toBe(4.9)

      wrapper.unmount()
    })

    it('wipe con KRC (sílabas) tal y como lo almacena el backend', async () => {
      mockInvoke((cmd: string) => {
        if (cmd === 'get_lyrics') {
          return {
            id: 51,
            track_id: 101,
            format: 'lrc',
            sync_level: 'word',
            source: 'kugou.com',
            content: '[00:12.00]<00:12.00>我<00:12.30>爱<00:12.60>你',
            language: 'zh',
            embedded_in_file: false,
            created_at: '2026-11-21 00:00:00',
          }
        }
        return null
      })

      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.positionSec.value = 12.45
      player.openFullscreen()
      await paint()

      // #37 (pruebas v0.6.6): ya no hay etiqueta de sincronización encima de la letra.
      expect(docQuery('[data-testid="lyrics-sync-badge"]')).toBe(null)
      const line = docQuery('[data-testid="lyric-line-0"]')!
      expect(line.textContent).toBe('我爱你')
      // 我 (12.00) cantada · 爱 (12.30) activa · 你 (12.60) pendiente.
      expect(docQuery('[data-testid="lyric-word-0-0"]')!.classList.contains('karaoke-word--sung')).toBe(true)
      expect(docQuery('[data-testid="lyric-word-0-1"]')!.classList.contains('karaoke-word--active')).toBe(true)
      expect(docQuery('[data-testid="lyric-word-0-2"]')!.classList.contains('karaoke-word--pending')).toBe(true)

      docQuery('[data-testid="lyric-word-0-2"]')!.click()
      await paint()
      expect(player.positionSec.value).toBe(12.6)

      wrapper.unmount()
    })

    it('#793: una versión TTML por sílabas se rellena sílaba a sílaba y el pin se ve en la cabecera', async () => {
      mockInvoke((cmd: string) => {
        if (cmd === 'get_lyrics') {
          return {
            id: -7,
            track_id: 101,
            format: 'ttml',
            sync_level: 'syllable',
            source: 'Apple Music TTML',
            content:
              '<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="00:02.000" end="00:04.000">' +
              '<span begin="00:02.000" end="00:02.500">Mu</span><span begin="00:02.500" end="00:03.000">sic</span></p></div></body></tt>',
            language: 'en',
            embedded_in_file: false,
            created_at: '2026-12-01 00:00:00',
          }
        }
        if (cmd === 'get_lyrics_versions') {
          return [
            { id: -7, track_id: 101, provider_id: 'apple_music_ttml', source: 'Apple Music TTML', language: 'en', format: 'ttml', sync_level: 'syllable', embedded_in_file: false, obtained_at: null, pinned: true, pinned_at: '2026-12-02', active: true },
            { id: -8, track_id: 101, provider_id: 'lrclib', source: 'lrclib', language: 'en', format: 'lrc', sync_level: 'line', embedded_in_file: false, obtained_at: null, pinned: false, pinned_at: null, active: false },
          ]
        }
        return null
      })

      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.positionSec.value = 2.25
      player.openFullscreen()
      await paint()

      expect(docQuery('[data-testid="lyrics-sync-badge"]')).toBe(null)
      expect(docQuery('[data-testid="lyrics-pinned-badge"]')).not.toBe(null)
      expect(docQuery('[data-testid="lyric-line-0"]')!.textContent).toBe('Music')
      const first = docQuery('[data-testid="lyric-word-0-0"]')!
      expect(first.classList.contains('karaoke-word--active')).toBe(true)
      expect(first.style.getPropertyValue('--word-fill')).toBe('50%')

      wrapper.unmount()
    })

    it('abre el booklet externamente con la ruta real (no una URL asset)', async () => {
      useRichMetadata()
      const invoked: Array<{ cmd: string; args?: Record<string, unknown> }> = []
      mockInvoke((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'get_track_metadata') return richMetadata
        if (cmd === 'open_local_sidecar') {
          invoked.push({ cmd, args })
          return null
        }
        return null
      })

      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      docQuery('[data-testid="tab-booklet"]')!.click()
      await paint()

      docQuery('[data-testid="booklet-open-external"]')!.click()
      await paint()

      expect(invoked).toHaveLength(1)
      expect(invoked[0].args).toEqual({ path: '/music/The Weeknd/Starboy/booklet.pdf' })

      wrapper.unmount()
    })

    // #822: la pestaña Booklet solo se muestra cuando la pista tiene booklet.
    it('no renderiza la pestaña Booklet sin booklet y sí con él', async () => {
      useRichMetadata({ booklet_path: null })
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      expect(docQuery('[data-testid="tab-lyrics"]')).not.toBe(null)
      expect(docQuery('[data-testid="tab-booklet"]')).toBe(null)
      wrapper.unmount()

      useRichMetadata()
      const wrapper2 = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      expect(docQuery('[data-testid="tab-booklet"]')).not.toBe(null)
      wrapper2.unmount()
    })

    it('al pasar de una pista con booklet a otra sin él oculta la pestaña y sale del panel', async () => {
      mockInvoke((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'get_track_metadata') {
          return args?.trackId === 102
            ? { ...richMetadata, track_id: 102, booklet_path: null }
            : richMetadata
        }
        return null
      })
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.openFullscreen()
      await paint()

      docQuery('[data-testid="tab-booklet"]')!.click()
      await paint()
      expect(docQuery('[data-testid="panel-booklet"]')).not.toBe(null)

      player.current.value = { ...sampleTrack, id: 102, title: 'Otra' }
      await paint()

      expect(docQuery('[data-testid="tab-booklet"]')).toBe(null)
      expect(docQuery('[data-testid="panel-booklet"]')).toBe(null)
      expect(docQuery('[data-testid="tab-lyrics"]')).not.toBe(null)
      wrapper.unmount()
    })
  })
})

/**
 * #735: «figura como reproduciéndose pero no suena nada». `ArrowDown` era un
 * atajo global de volumen: unas pulsaciones (pensadas para bajar por una lista)
 * dejan el volumen en 0, persistido, y la barra no decía nada.
 */
describe('#735: el mini reproductor avisa de que no hay sonido y lo recupera', () => {
  const player = usePlayer()

  beforeEach(() => {
    mockInvoke(() => null)
    player.stop()
    player.setMuted(false)
    player.setVolume(1)
  })

  async function mountPlaying() {
    const wrapper = mount(StatusBar)
    await paint()
    player.current.value = sampleTrack
    await paint()
    return wrapper
  }

  function lastArgs(cmd: string) {
    const calls = vi.mocked(invoke).mock.calls.filter(call => call[0] === cmd)
    return calls[calls.length - 1]?.[1]
  }

  it('bajar el volumen a 0 con Ctrl+ArrowDown queda a la vista y un clic devuelve el sonido', async () => {
    const wrapper = await mountPlaying()
    const control = () => wrapper.get('[data-testid="status-bar-volume"]')
    expect(control().text()).toContain('100%')

    for (let i = 0; i < 21; i++) {
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', ctrlKey: true, bubbles: true, cancelable: true }))
    }
    await paint()

    expect(lastArgs('player_set_volume')).toEqual({ volume: 0 })
    expect(control().text()).toContain('Muted')

    await control().trigger('click')
    await paint()

    expect(lastArgs('player_set_volume')).toEqual({ volume: 1 })
    expect(lastArgs('playback_state_set_volume')).toEqual({ volume: 1, muted: false })
    expect(control().text()).toContain('100%')

    wrapper.unmount()
  })

  it('un clic silencia y el siguiente recupera el volumen que había', async () => {
    const wrapper = await mountPlaying()
    const control = () => wrapper.get('[data-testid="status-bar-volume"]')
    player.setVolume(0.4)
    await paint()

    await control().trigger('click')
    await paint()
    expect(lastArgs('player_set_volume')).toEqual({ volume: 0 })
    expect(control().text()).toContain('Muted')

    await control().trigger('click')
    await paint()
    expect(lastArgs('player_set_volume')).toEqual({ volume: 0.4 })
    expect(control().text()).toContain('40%')

    wrapper.unmount()
  })

  it('C-39: barra de estado y pantalla completa muestran el mismo corazón', async () => {
    mockInvoke((cmd: string) => {
      if (cmd === 'get_favorite_ids') return []
      if (cmd === 'set_favorite') {
        return { entityType: 'track', entityId: 101, isFavorite: true, localOnly: false, pushed: ['qobuz'], failed: [], unsupported: [] }
      }
      return null
    })
    const wrapper = await mountPlaying()
    player.openFullscreen()
    await paint()
    const inBar = () => wrapper.find('[data-testid="status-bar-player"] [data-testid="favorite-button"]')
    const inFullscreen = () => docQuery('[data-testid="fullscreen-player"] [data-testid="favorite-button"]')
    expect(inBar().attributes('aria-pressed')).toBe('false')
    inFullscreen()!.click()
    await paint()
    expect(inBar().attributes('aria-pressed')).toBe('true')
    expect(inFullscreen()!.getAttribute('aria-pressed')).toBe('true')
    player.closeFullscreen()
  })
})

describe('Reduced motion & animated cover video controls (WCAG 2.2 SC 2.2.2 / 2.3.3)', () => {
  const player = usePlayer()
  const originalMatchMedia = window.matchMedia

  function mockReducedMotion(reduced: boolean) {
    Object.defineProperty(window, 'matchMedia', {
      configurable: true,
      writable: true,
      value: vi.fn((query: string) => ({
        matches: reduced && query.includes('prefers-reduced-motion'),
        media: query,
        onchange: null,
        addListener: vi.fn(),
        removeListener: vi.fn(),
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
        dispatchEvent: vi.fn(),
      })),
    })
  }

  beforeEach(() => {
    player.stop()
    player.closeFullscreen()
    mockInvoke((cmd: string, args: any) => {
      if (cmd === 'get_track_metadata') {
        const id = args?.trackId ?? args?.track_id ?? 101
        return {
          track_id: id,
          title: id === 102 ? 'Blinding Lights' : 'Starboy',
          artist_name: 'The Weeknd',
          album_name: 'After Hours',
          duration_ms: 200000,
          cover_art_url: 'https://example.com/hd-cover.jpg',
          animated_cover_path: `/music/track-${id}/cover.mp4`,
          sources: [],
        }
      }
      if (cmd === 'get_lyrics') return null
      if (cmd === 'get_lyrics_versions') return []
      return null
    })
  })

  it('defaults coverViewMode to static HD on mount and track change when reduced motion is active, without autoplaying video', async () => {
    mockReducedMotion(true)
    try {
      const wrapper = mount(FullscreenPlayer)
      player.current.value = { ...sampleTrack, id: 101 }
      player.openFullscreen()
      await paint()

      // Should default to Static HD even though animated cover exists
      expect(docQuery('[data-testid="hd-cover-img"]')).not.toBeNull()
      expect(docQuery('[data-testid="animated-cover-video"]')).toBeNull()
      expect(docQuery('[data-testid="toggle-cover-mode"]')?.textContent).toContain('Static HD')
      expect(docQuery('[data-testid="toggle-cover-mode"]')?.getAttribute('aria-pressed')).toBe('false')

      // Track change must keep Static HD instead of resetting to animated
      player.current.value = { ...sampleTrack, id: 102, title: 'Blinding Lights' }
      await paint()
      expect(docQuery('[data-testid="hd-cover-img"]')).not.toBeNull()
      expect(docQuery('[data-testid="animated-cover-video"]')).toBeNull()

      // User can still manually opt into Animated; video does not have autoplay
      ;(docQuery('[data-testid="toggle-cover-mode"]') as HTMLButtonElement).click()
      await paint()
      const video = docQuery('[data-testid="animated-cover-video"]') as HTMLVideoElement
      expect(video).not.toBeNull()
      expect(video.hasAttribute('autoplay')).toBe(false)

      wrapper.unmount()
    } finally {
      Object.defineProperty(window, 'matchMedia', { configurable: true, writable: true, value: originalMatchMedia })
    }
  })

  it('provides a pause/play control on the animated cover video', async () => {
    mockReducedMotion(false)
    try {
      const wrapper = mount(FullscreenPlayer)
      player.current.value = { ...sampleTrack, id: 101 }
      player.openFullscreen()
      await paint()

      const video = docQuery('[data-testid="animated-cover-video"]') as HTMLVideoElement
      expect(video).not.toBeNull()
      const pauseSpy = vi.spyOn(video, 'pause').mockImplementation(() => {})
      const playSpy = vi.spyOn(video, 'play').mockImplementation(() => Promise.resolve())
      Object.defineProperty(video, 'paused', { configurable: true, get: () => false })

      const toggleBtn = docQuery('[data-testid="toggle-animated-cover-playback"]') as HTMLButtonElement
      expect(toggleBtn).not.toBeNull()
      expect(toggleBtn.getAttribute('aria-label')).toBe('Pause animated cover')
      expect(toggleBtn.getAttribute('aria-pressed')).toBe('false')

      toggleBtn.click()
      await paint()
      expect(pauseSpy).toHaveBeenCalledTimes(1)
      expect(toggleBtn.getAttribute('aria-label')).toBe('Play animated cover')
      expect(toggleBtn.getAttribute('aria-pressed')).toBe('true')

      toggleBtn.click()
      await paint()
      expect(playSpy).toHaveBeenCalledTimes(1)
      expect(toggleBtn.getAttribute('aria-label')).toBe('Pause animated cover')
      expect(toggleBtn.getAttribute('aria-pressed')).toBe('false')

      wrapper.unmount()
    } finally {
      Object.defineProperty(window, 'matchMedia', { configurable: true, writable: true, value: originalMatchMedia })
    }
  })
})

describe('Inline error recovery in FullscreenPlayer (playback, queue, lyrics)', () => {
  const player = usePlayer()

  beforeEach(() => {
    player.stop()
    player.closeFullscreen()
    mockInvoke((cmd: string, args: Record<string, unknown> | undefined) => {
      if (cmd === 'get_track_metadata') {
        const trackId = (args?.trackId as number) ?? 101
        return {
          track_id: trackId,
          title: `Track ${trackId}`,
          artist_name: 'Artist',
          album_name: 'Album',
          duration_ms: 180_000,
          sources: [],
        }
      }
      if (cmd === 'player_load_track') {
        return { seq: 1, duration_sec: 180, stream: null }
      }
      if (cmd === 'get_lyrics') return null
      if (cmd === 'resolve_track_lyrics') return { status: 'not_found', provider: '', strategy: '' }
      if (cmd === 'get_lyrics_versions') return []
      return null
    })
  })

  it('renders a ShellBanner for playback error/unavailable with working Retry and Skip buttons', async () => {
    const push = vi.fn()
    const wrapper = mount(FullscreenPlayer, {
      global: { provide: { [Symbol.for('router')]: { push } } },
    })
    player.current.value = { ...sampleTrack, id: 501 }
    player.queue.value = [{ entryId: 'q-next', trackId: 502, track: { ...sampleTrack, id: 502, title: 'Next Track' } }]
    player.error.value = 'Audio output unavailable: device busy'
    player.openFullscreen()
    await paint()

    const banner = docQuery('[data-testid="fullscreen-playback-error"]')
    expect(banner).not.toBeNull()
    expect(banner!.textContent).toContain('Audio output unavailable: device busy')

    const retryBtn = docQuery('[data-testid="fullscreen-playback-retry"]') as HTMLButtonElement
    expect(retryBtn).not.toBeNull()
    retryBtn.click()
    await paint()

    expect(player.error.value).toBeNull()
    expect(docQuery('[data-testid="fullscreen-playback-error"]')).toBeNull()

    // Unavailable state with Skip button advances to next queued track
    player.error.value = 'No playable source found'
    await paint()
    expect(docQuery('[data-testid="fullscreen-playback-error"]')?.textContent).toContain('Source unavailable')
    const skipBtn = docQuery('[data-testid="fullscreen-playback-skip"]') as HTMLButtonElement
    skipBtn.click()
    await paint()
    expect(player.current.value?.id).toBe(502)

    wrapper.unmount()
  })

  it('displays queue row promotionError with an inline Retry button and keeps row height stable', async () => {
    const wrapper = mount(FullscreenPlayer)
    player.current.value = { ...sampleTrack, id: 503 }
    player.queue.value = [
      {
        entryId: 'q-failed',
        trackId: 504,
        promotionError: 'Provider rate limit exceeded',
        track: { ...sampleTrack, id: 504, title: 'Blocked Track' },
      },
    ]
    player.openFullscreen()
    await paint()

    ;(docQuery('[data-testid="tab-queue"]') as HTMLButtonElement).click()
    await paint()

    const row = docQuery('[data-testid="queue-row"]')
    expect(row).not.toBeNull()
    expect(row!.style.height).toBe('56px')
    expect(docQuery('[data-testid="queue-row-error"]')?.textContent).toContain('Provider rate limit exceeded')

    const retryBtn = docQuery('[data-testid="queue-row-retry"]') as HTMLButtonElement
    expect(retryBtn).not.toBeNull()
    retryBtn.click()
    await paint()

    expect(player.current.value?.id).toBe(504)
    wrapper.unmount()
  })

  it('shows empty queue guidance and a working Go to Library button', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', name: 'Home', component: { template: '<div />' } },
        { path: '/library', name: 'Library', component: { template: '<div />' } },
      ],
    })
    await router.push('/')
    await router.isReady()
    const wrapper = mount(FullscreenPlayer, {
      global: { plugins: [router] },
    })
    player.current.value = { ...sampleTrack, id: 505 }
    player.queue.value = []
    player.openFullscreen()
    await paint()

    ;(docQuery('[data-testid="tab-queue"]') as HTMLButtonElement).click()
    await paint()

    const queueScroll = docQuery('[data-testid="queue-scroll"]')
    expect(queueScroll?.textContent).toContain('No more tracks in the queue')
    expect(queueScroll?.textContent).toContain('Add tracks from your library to keep the music going.')
    const goBtn = Array.from(queueScroll?.querySelectorAll('button') ?? []).find(
      (btn) => btn.textContent?.trim() === 'Go to Library',
    )
    expect(goBtn).toBeDefined()
    goBtn!.click()
    await paint()
    expect(player.isFullscreenOpen.value).toBe(false)
    expect(router.currentRoute.value.name).toBe('Library')

    wrapper.unmount()
  })

  it('renders a dedicated lyrics error state with Retry distinct from empty lyrics', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    let shouldFail = true
    mockInvoke((cmd: string, args: Record<string, unknown> | undefined) => {
      if (cmd === 'get_track_metadata') {
        const trackId = (args?.trackId as number) ?? 506
        return {
          track_id: trackId,
          title: `Track ${trackId}`,
          artist_name: 'Artist',
          album_name: 'Album',
          duration_ms: 180_000,
          sources: [],
        }
      }
      if (cmd === 'get_lyrics') return null
      if (cmd === 'resolve_track_lyrics') {
        if (shouldFail) throw new Error('Lyrics service unreachable')
        return { status: 'not_found', provider: '', strategy: '' }
      }
      if (cmd === 'get_lyrics_versions') return []
      return null
    })

    const wrapper = mount(FullscreenPlayer)
    player.current.value = { ...sampleTrack, id: 506, title: 'Lyrics Error Track' }
    player.openFullscreen()
    await paint()

    const errorPanel = docQuery('[data-testid="lyrics-error"]')
    expect(errorPanel).not.toBeNull()
    expect(errorPanel!.textContent).toContain('Lyrics service unreachable')

    // Retry when service recovers with no lyrics -> shows standard empty lyrics state
    shouldFail = false
    ;(docQuery('[data-testid="lyrics-error-retry"]') as HTMLButtonElement).click()
    await paint()

    expect(docQuery('[data-testid="lyrics-error"]')).toBeNull()
    expect(docQuery('[data-testid="panel-lyrics"]')?.textContent).toContain('No lyrics available for this track')

    wrapper.unmount()
  })
})

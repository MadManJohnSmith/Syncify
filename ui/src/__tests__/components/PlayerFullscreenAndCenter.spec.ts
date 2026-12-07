import { describe, it, expect, vi, beforeEach, beforeAll } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import { usePlayer } from '@/composables/usePlayer'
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

    it('rellena la línea activa palabra a palabra y busca al hacer click en una palabra', async () => {
      useRichMetadata()
      const wrapper = mount(FullscreenPlayer)
      player.current.value = sampleTrack
      player.positionSec.value = 4.6
      player.openFullscreen()
      await paint()

      // El badge dice la verdad: hay timings de palabra en la fuente almacenada.
      const badge = docQuery('[data-testid="lyrics-sync-badge"]')!
      expect(badge.textContent).toContain('Karaoke (word)')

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
  })
})

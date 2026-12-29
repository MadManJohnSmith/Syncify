import { describe, expect, it } from 'vitest'
import {
  SERVICE_METADATA,
  STREAMING_SERVICE_IDS,
  formatServiceName,
  getServiceBadgeClass,
  getServiceBgClass,
  getServiceInitial,
  getServiceLogBadgeClass,
  getServiceMaterialIcon,
  getServiceMetadata,
  getServiceSolidBadgeClass,
  normalizeServiceKey,
} from '@/utils/serviceMetadata'

describe('serviceMetadata registry', () => {
  describe('normalizeServiceKey', () => {
    it('normalizes canonical keys and known aliases', () => {
      expect(normalizeServiceKey('spotify')).toBe('spotify')
      expect(normalizeServiceKey('  Qobuz  ')).toBe('qobuz')
      expect(normalizeServiceKey('apple')).toBe('apple_music')
      expect(normalizeServiceKey('apple_music')).toBe('apple_music')
      expect(normalizeServiceKey('applemusic')).toBe('apple_music')
      expect(normalizeServiceKey('Apple Music')).toBe('apple_music')
      expect(normalizeServiceKey('apple-music')).toBe('apple_music')
      expect(normalizeServiceKey('musix')).toBe('musixmatch')
      expect(normalizeServiceKey('musixmatch')).toBe('musixmatch')
      expect(normalizeServiceKey('last_fm')).toBe('lastfm')
      expect(normalizeServiceKey('last.fm')).toBe('lastfm')
      expect(normalizeServiceKey('Last.fm')).toBe('lastfm')
      expect(normalizeServiceKey('amazon')).toBe('amazon_music')
      expect(normalizeServiceKey('amazon_music')).toBe('amazon_music')
      expect(normalizeServiceKey('youtube_music')).toBe('youtube_music')
      expect(normalizeServiceKey('YouTube Music')).toBe('youtube_music')
    })

    it('handles empty and nullish inputs safely', () => {
      expect(normalizeServiceKey('')).toBe('')
      expect(normalizeServiceKey('   ')).toBe('')
      expect(normalizeServiceKey(null)).toBe('')
      expect(normalizeServiceKey(undefined)).toBe('')
    })
  })

  describe('formatServiceName', () => {
    it('formats streaming providers and auxiliary services consistently', () => {
      expect(formatServiceName('spotify')).toBe('Spotify')
      expect(formatServiceName('qobuz')).toBe('Qobuz')
      expect(formatServiceName('tidal')).toBe('Tidal')
      expect(formatServiceName('deezer')).toBe('Deezer')
      expect(formatServiceName('soundcloud')).toBe('SoundCloud')
      expect(formatServiceName('apple')).toBe('Apple Music')
      expect(formatServiceName('apple_music')).toBe('Apple Music')
      expect(formatServiceName('applemusic')).toBe('Apple Music')
      expect(formatServiceName('musix')).toBe('Musixmatch')
      expect(formatServiceName('musicbrainz')).toBe('MusicBrainz')
      expect(formatServiceName('last_fm')).toBe('Last.fm')
      expect(formatServiceName('last.fm')).toBe('Last.fm')
      expect(formatServiceName('youtube')).toBe('YouTube')
      expect(formatServiceName('youtube_music')).toBe('YouTube Music')
      expect(formatServiceName('amazon')).toBe('Amazon Music')
      expect(formatServiceName('local')).toBe('Local')
    })

    it('falls back to title-casing unknown identifiers and empty string for blank inputs', () => {
      expect(formatServiceName('')).toBe('')
      expect(formatServiceName(null)).toBe('')
      expect(formatServiceName(undefined)).toBe('')
      expect(formatServiceName('bandcamp_pro')).toBe('Bandcamp Pro')
    })
  })

  describe('canonical metadata and tokens.css alignment', () => {
    it('exposes all six canonical streaming service ids', () => {
      expect(STREAMING_SERVICE_IDS).toEqual([
        'spotify',
        'qobuz',
        'tidal',
        'deezer',
        'soundcloud',
        'apple_music',
      ])
      for (const id of STREAMING_SERVICE_IDS) {
        expect(SERVICE_METADATA[id]).toBeDefined()
        expect(getServiceMetadata(id)?.id).toBe(id)
      }
    })

    it('aligns hex brand colors with tokens.css provider tokens', () => {
      expect(getServiceMetadata('spotify')?.color).toBe('#1ed760')
      expect(getServiceMetadata('qobuz')?.color).toBe('#1a8fe3')
      expect(getServiceMetadata('tidal')?.color).toBe('#00d4aa')
      expect(getServiceMetadata('deezer')?.color).toBe('#ff0092')
      expect(getServiceMetadata('apple')?.color).toBe('#fa243c')
      expect(getServiceMetadata('soundcloud')?.color).toBe('#ff5500')
      expect(getServiceMetadata('musix')?.color).toBe('#ff5a00')
      expect(getServiceMetadata('unknown_service')).toBeNull()
    })
  })

  describe('getServiceMaterialIcon', () => {
    it('returns canonical Material Symbols for known providers', () => {
      expect(getServiceMaterialIcon('spotify')).toBe('library_music')
      expect(getServiceMaterialIcon('qobuz')).toBe('album')
      expect(getServiceMaterialIcon('tidal')).toBe('waves')
      expect(getServiceMaterialIcon('deezer')).toBe('graphic_eq')
      expect(getServiceMaterialIcon('soundcloud')).toBe('cloud_queue')
      expect(getServiceMaterialIcon('apple')).toBe('music_note')
      expect(getServiceMaterialIcon('apple_music')).toBe('music_note')
      expect(getServiceMaterialIcon('musix')).toBe('lyrics')
    })

    it('supports default cloud fallback and custom fallback overrides', () => {
      expect(getServiceMaterialIcon('unknown')).toBe('cloud')
      expect(getServiceMaterialIcon('unknown', 'music_note')).toBe('music_note')
      expect(getServiceMaterialIcon(null)).toBe('cloud')
    })
  })

  describe('getServiceInitial', () => {
    it('returns canonical initials for known providers and aliases', () => {
      expect(getServiceInitial('spotify')).toBe('S')
      expect(getServiceInitial('qobuz')).toBe('Q')
      expect(getServiceInitial('tidal')).toBe('T')
      expect(getServiceInitial('deezer')).toBe('D')
      expect(getServiceInitial('soundcloud')).toBe('SC')
      expect(getServiceInitial('apple')).toBe('AM')
      expect(getServiceInitial('apple_music')).toBe('AM')
      expect(getServiceInitial('Apple Music')).toBe('AM')
      expect(getServiceInitial('local')).toBe('L')
    })

    it('falls back to first uppercase letter or question mark', () => {
      expect(getServiceInitial('bandcamp')).toBe('B')
      expect(getServiceInitial('')).toBe('?')
      expect(getServiceInitial(undefined)).toBe('?')
    })
  })

  describe('Tailwind badge and background class helpers', () => {
    it('returns literal Tailwind classes for bg, badge, log badge, and solid badge', () => {
      expect(getServiceBgClass('tidal')).toBe('bg-provider-tidal/10 text-provider-tidal')
      expect(getServiceBgClass('apple')).toBe('bg-provider-apple/10 text-provider-apple')
      expect(getServiceBgClass('unknown')).toBe('bg-elevated text-ink-2')

      expect(getServiceBadgeClass('tidal')).toBe('bg-provider-tidal/15 text-provider-tidal')
      expect(getServiceBadgeClass('apple_music')).toBe('bg-provider-apple/15 text-provider-apple')
      expect(getServiceBadgeClass('unknown')).toBe('bg-elevated text-ink-2')

      expect(getServiceLogBadgeClass('qobuz')).toBe(
        'bg-provider-qobuz/10 text-provider-qobuz border border-provider-qobuz/20',
      )
      expect(getServiceLogBadgeClass('unknown')).toBeNull()

      expect(getServiceSolidBadgeClass('spotify')).toBe('bg-provider-spotify text-black')
      expect(getServiceSolidBadgeClass('qobuz')).toBe('bg-provider-qobuz text-white')
      expect(getServiceSolidBadgeClass('tidal')).toBe('bg-provider-tidal text-black')
      expect(getServiceSolidBadgeClass('apple')).toBe('bg-provider-apple text-white')
      expect(getServiceSolidBadgeClass('unknown')).toBe('bg-gray-500 text-white')
    })
  })
})

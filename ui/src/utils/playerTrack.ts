/**
 * Shared PlayerTrack mapper & metadata formatting helpers (QA WP-9: C-67).
 *
 * Accepts the various track shapes produced by Library, Playlists, Album/Artist
 * detail, Favorites, Search, context menus and `get_track_metadata`, producing
 * a lean `PlayerTrack` without leaking `file_path` or adding undefined keys.
 */
import type { PlayerTrack } from '@/composables/usePlayer'
import type { TrackMetadataWithSources } from '@/api/library'
import { formatClock } from './clock'
import { deliveredSpec } from './downloadQuality'

export interface PlayerTrackInput {
  id?: number
  track_id?: number
  title: string
  display_title?: string | null
  artist?: string | null
  artist_name?: string | null
  album?: string | null
  album_name?: string | null
  coverUrl?: string | null
  cover_art_url?: string | null
  albumArt?: string | null
  durationMs?: number | null
  duration_ms?: number | null
  quality?: string | null
  downloadQuality?: string | null
  download_quality?: string | null
  albumId?: number | null
  album_id?: number | null
  artistId?: number | null
  artist_id?: number | null
  explicit?: boolean | null
}

export interface FormatTrackDurationOptions {
  /** Fallback string when duration is missing, non-finite, or `<= 0`. Defaults to `'—'`. */
  empty?: string
  /** How milliseconds are rounded to whole seconds. Defaults to `'floor'`. */
  rounding?: 'floor' | 'round'
  /** Whether to emit `h:mm:ss` at or above 1 hour (`true`) or keep `m:ss` (`false`). Defaults to `true`. */
  showHours?: boolean
}

/** Formats a millisecond track duration as `m:ss` (or `h:mm:ss`), returning `—` when missing. */
export function formatTrackDuration(
  ms: number | null | undefined,
  options: FormatTrackDurationOptions = {},
): string {
  const { empty = '—', rounding = 'floor', showHours = true } = options
  if (ms == null || !Number.isFinite(ms) || ms <= 0) return empty
  return formatClock(ms / 1000, { rounding, showHours })
}

function formatKhz(sampleRate: number): string {
  const khz = sampleRate / 1000
  return Math.abs(khz % 1) < 0.001 ? `${khz.toFixed(0)}kHz` : `${khz.toFixed(1)}kHz`
}

/**
 * Derives a compact quality label from `get_track_metadata` (downloaded file
 * first, then highest-scored available source). Never returns `file_path`.
 */
export function resolveMetadataQuality(meta: TrackMetadataWithSources): string | null {
  const delivered = deliveredSpec({
    file_format: meta.file_format,
    bit_depth: meta.bit_depth,
    sample_rate: meta.sample_rate,
  })
  if (delivered) return delivered
  if (meta.file_format && meta.file_path) return meta.file_format.toUpperCase()

  const sources = meta.sources
  if (!sources || sources.length === 0) return null
  const best = [...sources].sort((a, b) => (b.qualityScore ?? 0) - (a.qualityScore ?? 0))[0]
  if (!best) return null
  const format = best.format ? best.format.toUpperCase() : ''
  if (best.bitDepth && best.sampleRate) {
    return `${format || 'FLAC'} ${best.bitDepth}/${formatKhz(best.sampleRate).replace(/kHz$/, '')}`
  }
  return format || null
}

/** Normalizes any track-like row into a `PlayerTrack`, keeping optional fields lean. */
export function toPlayerTrack(
  input: PlayerTrackInput,
  fallback?: { artist?: string | null; album?: string | null; coverUrl?: string | null; albumId?: number | null; artistId?: number | null },
): PlayerTrack {
  const id = input.id ?? input.track_id ?? 0
  const title = input.display_title || input.title
  const artist = input.artist ?? input.artist_name ?? fallback?.artist ?? ''
  const album = input.album ?? input.album_name ?? fallback?.album ?? null
  const coverUrl = input.coverUrl || input.cover_art_url || input.albumArt || fallback?.coverUrl || null
  const durationMs = input.durationMs ?? input.duration_ms ?? null
  const quality = input.downloadQuality || input.download_quality || input.quality || null
  const albumId = input.albumId ?? input.album_id ?? fallback?.albumId ?? null
  const artistId = input.artistId ?? input.artist_id ?? fallback?.artistId ?? null
  const explicit = input.explicit

  const out: PlayerTrack = { id, title, artist, album, coverUrl }
  if (durationMs != null && Number.isFinite(durationMs) && durationMs > 0) out.durationMs = durationMs
  if (quality && quality !== '—') out.quality = quality
  if (albumId != null && Number.isFinite(albumId)) out.albumId = albumId
  if (artistId != null && Number.isFinite(artistId)) out.artistId = artistId
  if (typeof explicit === 'boolean') out.explicit = explicit
  return out
}

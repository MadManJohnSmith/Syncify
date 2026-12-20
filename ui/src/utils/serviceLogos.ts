/**
 * Official provider marks bundled with the app. One place maps every service
 * id the backend, the lyrics cascade and the UI use (including variants such
 * as `spotify_color` or `lrclib_synced`) to the asset that represents it.
 *
 * Logos always render through `<img>` (see ServiceLogo.vue): inlining them
 * would let the gradient ids of `qobuz.svg` and `qqmusic.svg` collide when
 * several marks are on screen at once.
 */
import spotify from '@/assets/logos/spotify.svg'
import qobuz from '@/assets/logos/qobuz.svg'
import tidal from '@/assets/logos/tidal.svg'
import deezer from '@/assets/logos/deezer.svg'
import soundcloud from '@/assets/logos/soundcloud.svg'
import appleMusic from '@/assets/logos/apple-music.svg'
import musicbrainz from '@/assets/logos/musicbrainz.svg'
import lastfm from '@/assets/logos/lastfm.svg'
import discogs from '@/assets/logos/discogs.svg'
import musixmatch from '@/assets/logos/musixmatch.svg'
import kugou from '@/assets/logos/kugou.svg'
import netease from '@/assets/logos/netease.svg'
import qqmusic from '@/assets/logos/qqmusic.svg'
import lrclib from '@/assets/logos/lrclib.png'
import lyricsplus from '@/assets/logos/lyricsplus.png'
import tekstowo from '@/assets/logos/tekstowo.png'
import ultrastar from '@/assets/logos/ultrastar.png'

export interface ServiceLogoMeta {
  /** Canonical key of the service. */
  key: string
  /** Human name, used as the image's alt text when the logo is not decorative. */
  label: string
  src: string
  /** Black marks that must be inverted on dark themes. */
  monoDark?: boolean
}

const LOGOS: Record<string, ServiceLogoMeta> = {
  spotify: { key: 'spotify', label: 'Spotify', src: spotify },
  qobuz: { key: 'qobuz', label: 'Qobuz', src: qobuz },
  tidal: { key: 'tidal', label: 'Tidal', src: tidal, monoDark: true },
  deezer: { key: 'deezer', label: 'Deezer', src: deezer },
  soundcloud: { key: 'soundcloud', label: 'SoundCloud', src: soundcloud },
  apple_music: { key: 'apple_music', label: 'Apple Music', src: appleMusic },
  musicbrainz: { key: 'musicbrainz', label: 'MusicBrainz', src: musicbrainz },
  lastfm: { key: 'lastfm', label: 'Last.fm', src: lastfm },
  discogs: { key: 'discogs', label: 'Discogs', src: discogs, monoDark: true },
  musixmatch: { key: 'musixmatch', label: 'Musixmatch', src: musixmatch },
  kugou: { key: 'kugou', label: 'Kugou', src: kugou },
  netease: { key: 'netease', label: 'NetEase', src: netease },
  qqmusic: { key: 'qqmusic', label: 'QQ Music', src: qqmusic },
  lrclib: { key: 'lrclib', label: 'LRCLIB', src: lrclib },
  lyricsplus: { key: 'lyricsplus', label: 'LyricsPlus', src: lyricsplus },
  tekstowo: { key: 'tekstowo', label: 'Tekstowo', src: tekstowo },
  ultrastar: { key: 'ultrastar', label: 'UltraStar', src: ultrastar },
}

/** Exact ids and prefixes (`spotify_color`, `lrclib_synced`, ...) per logo. */
const ALIASES: ReadonlyArray<readonly [string, string]> = [
  ['spotify', 'spotify'],
  ['qobuz', 'qobuz'],
  ['tidal', 'tidal'],
  ['deezer', 'deezer'],
  ['soundcloud', 'soundcloud'],
  ['apple', 'apple_music'],
  ['musicbrainz', 'musicbrainz'],
  ['mb', 'musicbrainz'],
  ['lastfm', 'lastfm'],
  ['last_fm', 'lastfm'],
  ['discogs', 'discogs'],
  ['musixmatch', 'musixmatch'],
  ['musix', 'musixmatch'],
  ['kugou', 'kugou'],
  ['netease', 'netease'],
  ['qqmusic', 'qqmusic'],
  ['qq_music', 'qqmusic'],
  ['lrclib', 'lrclib'],
  ['lyricsplus', 'lyricsplus'],
  ['tekstowo', 'tekstowo'],
  ['ultrastar', 'ultrastar'],
]

export function normalizeServiceKey(service: string | null | undefined): string {
  return String(service ?? '')
    .toLowerCase()
    .trim()
    .replace(/[\s.-]+/g, '_')
}

/** Logo for a service id or provider id; null when the app has none. */
export function resolveServiceLogo(service: string | null | undefined): ServiceLogoMeta | null {
  const key = normalizeServiceKey(service)
  if (!key) return null
  for (const [alias, logo] of ALIASES) {
    if (key === alias || key.startsWith(`${alias}_`)) return LOGOS[logo]
  }
  return null
}

export function hasServiceLogo(service: string | null | undefined): boolean {
  return resolveServiceLogo(service) !== null
}

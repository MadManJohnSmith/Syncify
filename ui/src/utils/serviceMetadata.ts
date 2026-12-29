/**
 * Canonical registry for streaming and auxiliary service metadata across the UI.
 *
 * Single source of truth for:
 * - Service key normalization and alias resolution
 * - Display names
 * - Material Symbols icon names
 * - Short initials
 * - Tailwind utility classes (soft bg, badge, bordered log badge, solid pill)
 * - Canonical brand colors aligned with `ui/src/styles/tokens.css`
 *
 * IMPORTANT: Every Tailwind class string below is written as a complete literal
 * so Tailwind static scanning preserves all utility classes in production builds.
 */

export const STREAMING_SERVICE_IDS = [
  'spotify',
  'qobuz',
  'tidal',
  'deezer',
  'soundcloud',
  'apple_music',
] as const

export type StreamingServiceId = (typeof STREAMING_SERVICE_IDS)[number]

export interface ServiceMetadata {
  /** Canonical normalized service key (e.g. 'spotify', 'apple_music'). */
  readonly id: string
  /** Canonical human-readable brand name. */
  readonly displayName: string
  /** Canonical Material Symbols Outlined icon name. */
  readonly materialIcon: string
  /** Short badge initial (e.g. 'S', 'AM', 'SC'). */
  readonly initial: string
  /** Canonical hex color matching `ui/src/styles/tokens.css`. */
  readonly color: string
  /** CSS custom property reference from `ui/src/styles/tokens.css`. */
  readonly colorToken: string
  /** Soft icon-container classes (/10 opacity). */
  readonly bgClass: string
  /** Soft badge classes (/15 opacity). */
  readonly badgeClass: string
  /** Bordered log badge classes (/10 opacity + /20 border). */
  readonly logBadgeClass: string
  /** Solid pill badge classes backed by `--provider-*` tokens. */
  readonly solidBadgeClass: string
}

const DEFAULT_BG_CLASS = 'bg-elevated text-ink-2'
const DEFAULT_BADGE_CLASS = 'bg-elevated text-ink-2'
const DEFAULT_SOLID_BADGE_CLASS = 'bg-gray-500 text-white'
const DEFAULT_MATERIAL_ICON = 'cloud'

const SERVICE_KEY_ALIASES: Readonly<Record<string, string>> = {
  apple: 'apple_music',
  apple_music: 'apple_music',
  applemusic: 'apple_music',
  musix: 'musixmatch',
  musixmatch: 'musixmatch',
  last_fm: 'lastfm',
  lastfm: 'lastfm',
  amazon: 'amazon_music',
  amazon_music: 'amazon_music',
  youtube_music: 'youtube_music',
  youtube: 'youtube',
}

/**
 * Canonical metadata for providers with dedicated visual tokens and icons.
 */
export const SERVICE_METADATA: Readonly<Record<string, ServiceMetadata>> = {
  spotify: {
    id: 'spotify',
    displayName: 'Spotify',
    materialIcon: 'library_music',
    initial: 'S',
    color: '#1ed760',
    colorToken: 'var(--provider-spotify)',
    bgClass: 'bg-provider-spotify/10 text-provider-spotify',
    badgeClass: 'bg-provider-spotify/15 text-provider-spotify',
    logBadgeClass: 'bg-provider-spotify/10 text-provider-spotify border border-provider-spotify/20',
    solidBadgeClass: 'bg-provider-spotify text-black',
  },
  qobuz: {
    id: 'qobuz',
    displayName: 'Qobuz',
    materialIcon: 'album',
    initial: 'Q',
    color: '#1a8fe3',
    colorToken: 'var(--provider-qobuz)',
    bgClass: 'bg-provider-qobuz/10 text-provider-qobuz',
    badgeClass: 'bg-provider-qobuz/15 text-provider-qobuz',
    logBadgeClass: 'bg-provider-qobuz/10 text-provider-qobuz border border-provider-qobuz/20',
    solidBadgeClass: 'bg-provider-qobuz text-white',
  },
  tidal: {
    id: 'tidal',
    displayName: 'Tidal',
    materialIcon: 'waves',
    initial: 'T',
    color: '#00d4aa',
    colorToken: 'var(--provider-tidal)',
    bgClass: 'bg-provider-tidal/10 text-provider-tidal',
    badgeClass: 'bg-provider-tidal/15 text-provider-tidal',
    logBadgeClass: 'bg-provider-tidal/10 text-provider-tidal border border-provider-tidal/20',
    solidBadgeClass: 'bg-provider-tidal text-black',
  },
  deezer: {
    id: 'deezer',
    displayName: 'Deezer',
    materialIcon: 'graphic_eq',
    initial: 'D',
    color: '#ff0092',
    colorToken: 'var(--provider-deezer)',
    bgClass: 'bg-provider-deezer/10 text-provider-deezer',
    badgeClass: 'bg-provider-deezer/15 text-provider-deezer',
    logBadgeClass: 'bg-provider-deezer/10 text-provider-deezer border border-provider-deezer/20',
    solidBadgeClass: 'bg-provider-deezer text-white',
  },
  soundcloud: {
    id: 'soundcloud',
    displayName: 'SoundCloud',
    materialIcon: 'cloud_queue',
    initial: 'SC',
    color: '#ff5500',
    colorToken: 'var(--provider-soundcloud)',
    bgClass: 'bg-provider-soundcloud/10 text-provider-soundcloud',
    badgeClass: 'bg-provider-soundcloud/15 text-provider-soundcloud',
    logBadgeClass: 'bg-provider-soundcloud/10 text-provider-soundcloud border border-provider-soundcloud/20',
    solidBadgeClass: 'bg-provider-soundcloud text-white',
  },
  apple_music: {
    id: 'apple_music',
    displayName: 'Apple Music',
    materialIcon: 'music_note',
    initial: 'AM',
    color: '#fa243c',
    colorToken: 'var(--provider-apple)',
    bgClass: 'bg-provider-apple/10 text-provider-apple',
    badgeClass: 'bg-provider-apple/15 text-provider-apple',
    logBadgeClass: 'bg-provider-apple/10 text-provider-apple border border-provider-apple/20',
    solidBadgeClass: 'bg-provider-apple text-white',
  },
  musixmatch: {
    id: 'musixmatch',
    displayName: 'Musixmatch',
    materialIcon: 'lyrics',
    initial: 'M',
    color: '#ff5a00',
    colorToken: 'var(--provider-musixmatch)',
    bgClass: 'bg-provider-musixmatch/10 text-provider-musixmatch',
    badgeClass: 'bg-provider-musixmatch/15 text-provider-musixmatch',
    logBadgeClass: 'bg-provider-musixmatch/10 text-provider-musixmatch border border-provider-musixmatch/20',
    solidBadgeClass: 'bg-provider-musixmatch text-white',
  },
}

/**
 * Display names for auxiliary / non-streaming services that do not carry
 * dedicated `--provider-*` color tokens.
 */
const AUXILIARY_SERVICE_NAMES: Readonly<Record<string, string>> = {
  musicbrainz: 'MusicBrainz',
  lastfm: 'Last.fm',
  youtube: 'YouTube',
  youtube_music: 'YouTube Music',
  amazon_music: 'Amazon Music',
  local: 'Local',
}

/**
 * Normalize any raw service identifier or alias into a canonical snake_case key.
 *
 * Examples:
 * - `'Apple Music'` / `'apple'` / `'applemusic'` -> `'apple_music'`
 * - `'Last.fm'` / `'last_fm'` -> `'lastfm'`
 * - `'musix'` -> `'musixmatch'`
 * - `'amazon'` -> `'amazon_music'`
 */
export function normalizeServiceKey(service: string | null | undefined): string {
  const raw = String(service ?? '')
    .toLowerCase()
    .trim()
    .replace(/[\s.-]+/g, '_')
  if (!raw) return ''
  return SERVICE_KEY_ALIASES[raw] ?? raw
}

/**
 * Look up full canonical metadata for a known visual provider, or null if unknown.
 */
export function getServiceMetadata(service: string | null | undefined): ServiceMetadata | null {
  const key = normalizeServiceKey(service)
  if (!key) return null
  return SERVICE_METADATA[key] ?? null
}

/**
 * Format any raw service identifier or alias into its canonical display name.
 */
export function formatServiceName(service: string | null | undefined): string {
  const key = normalizeServiceKey(service)
  if (!key) return ''
  const meta = SERVICE_METADATA[key]
  if (meta) return meta.displayName
  const aux = AUXILIARY_SERVICE_NAMES[key]
  if (aux) return aux
  return key
    .split('_')
    .filter(Boolean)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(' ')
}

/**
 * Return the canonical Material Symbols icon name for a service.
 * Callers can specify a custom fallback (defaults to `'cloud'`).
 */
export function getServiceMaterialIcon(
  service: string | null | undefined,
  fallback: string = DEFAULT_MATERIAL_ICON,
): string {
  return getServiceMetadata(service)?.materialIcon ?? fallback
}

/**
 * Return the canonical short initial for a service badge (e.g. `'AM'`, `'SC'`, `'Q'`, `'L'`).
 */
export function getServiceInitial(service: string | null | undefined): string {
  const meta = getServiceMetadata(service)
  if (meta) return meta.initial
  const canonical = formatServiceName(service).trim()
  return canonical.charAt(0).toUpperCase() || '?'
}

/**
 * Return soft icon-container Tailwind classes (`/10` background tint).
 */
export function getServiceBgClass(service: string | null | undefined): string {
  return getServiceMetadata(service)?.bgClass ?? DEFAULT_BG_CLASS
}

/**
 * Return soft badge Tailwind classes (`/15` background tint).
 */
export function getServiceBadgeClass(service: string | null | undefined): string {
  return getServiceMetadata(service)?.badgeClass ?? DEFAULT_BADGE_CLASS
}

/**
 * Return bordered log badge Tailwind classes for a known provider, or null if not a known provider.
 */
export function getServiceLogBadgeClass(service: string | null | undefined): string | null {
  return getServiceMetadata(service)?.logBadgeClass ?? null
}

/**
 * Return solid pill badge Tailwind classes backed by `--provider-*` tokens.
 */
export function getServiceSolidBadgeClass(service: string | null | undefined): string {
  return getServiceMetadata(service)?.solidBadgeClass ?? DEFAULT_SOLID_BADGE_CLASS
}

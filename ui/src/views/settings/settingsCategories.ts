/**
 * Canonical registry of Settings categories shared by SettingsView and CommandPalette.
 */
import { ICONS, type IconName } from '@/design/icons'

export type SettingsCategoryGroup = 'all' | 'core' | 'media' | 'sync'

export interface SettingsSection {
  id: string
  label: string
  description: string
  keywords: string[]
}

export interface SettingsCategory {
  id: string
  group: Exclude<SettingsCategoryGroup, 'all'>
  name: string
  icon: IconName
  desc: string
  keywords: string[]
  sections: SettingsSection[]
}

export const SETTINGS_CATEGORY_GROUPS: readonly { id: SettingsCategoryGroup; label: string }[] = [
  { id: 'all', label: 'All Categories' },
  { id: 'core', label: 'Core & UI' },
  { id: 'media', label: 'Media & Audio' },
  { id: 'sync', label: 'Sync & System' },
]

export const SETTINGS_CATEGORIES: readonly SettingsCategory[] = [
  {
    id: 'general',
    group: 'core',
    name: 'General',
    icon: ICONS.settings.general,
    desc: 'Application behavior and storage paths',
    keywords: ['download location', 'storage', 'paths', 'startup', 'boot', 'behavior'],
    sections: [
      {
        id: 'general-behavior',
        label: 'Application Behavior',
        description: 'Startup on boot, minimized launch, and system tray close behavior',
        keywords: ['startup', 'boot', 'minimized', 'tray', 'close to tray', 'exit'],
      },
      {
        id: 'general-notifications',
        label: 'Notifications',
        description: 'In-app and tray notifications for downloads, syncs, errors, and backups',
        keywords: ['notifications', 'alerts', 'tray notifications', 'toast', 'completion', 'errors'],
      },
      {
        id: 'general-storage',
        label: 'Storage',
        description: 'Download directory, folder status, free space, and staging location',
        keywords: ['download directory', 'download location', 'storage', 'staging', 'temp', 'paths', 'free space'],
      },
    ],
  },
  {
    id: 'appearance',
    group: 'core',
    name: 'Appearance',
    icon: ICONS.settings.appearance,
    desc: 'Color themes, interface tint and WebKit rendering',
    keywords: ['theme', 'dark', 'light', 'colors', 'tint', 'webkit', 'rendering', 'ui'],
    sections: [
      {
        id: 'appearance-density',
        label: 'Spacing density',
        description: 'Switch between Cozy and Compact high-density layout',
        keywords: ['density', 'cozy', 'compact', 'spacing', 'layout'],
      },
      {
        id: 'appearance-themes',
        label: 'Color themes',
        description: 'System color palettes and Chameleon tint intensity',
        keywords: ['theme', 'themes', 'dark', 'light', 'colors', 'palette', 'chameleon', 'tint'],
      },
      {
        id: 'appearance-service-themes',
        label: 'Service themes',
        description: 'Streaming service palettes and dynamic cover color',
        keywords: ['service themes', 'dynamic cover', 'cover color', 'accent', 'palette'],
      },
      {
        id: 'appearance-composition',
        label: 'Rendering composition',
        description: 'WebKitGTK window painting and GPU composition mode',
        keywords: ['webkit', 'webkitgtk', 'composition', 'rendering', 'gpu', 'hardware acceleration'],
      },
    ],
  },
  {
    id: 'services',
    group: 'sync',
    name: 'Services & Priorities',
    icon: ICONS.settings.services,
    desc: 'Manage connections and download order',
    keywords: ['accounts', 'connected accounts', 'providers', 'priority', 'download order', 'streaming'],
    sections: [
      {
        id: 'services-accounts',
        label: 'Service Accounts',
        description: 'Connect, switch, or remove accounts and pick preferred download accounts',
        keywords: ['accounts', 'connected accounts', 'spotify', 'qobuz', 'tidal', 'deezer', 'soundcloud', 'apple music', 'login', 'auto-import'],
      },
      {
        id: 'services-priority',
        label: 'Download Priority',
        description: 'Order in which streaming services are tried when downloading tracks',
        keywords: ['priority', 'download order', 'providers', 'ranking', 'reorder'],
      },
    ],
  },
  {
    id: 'quality',
    group: 'media',
    name: 'Audio Quality',
    icon: ICONS.settings.quality,
    desc: 'Format preferences and limits',
    keywords: ['flac', 'mp3', 'bitrate', 'format', 'lossless', 'hi-res', 'quality'],
    sections: [
      {
        id: 'quality-global',
        label: 'Global maximum quality',
        description: 'Strict effective download ceiling across all services',
        keywords: ['ceiling', 'global quality', 'max quality', 'hi-res', 'lossless', '320 kbps'],
      },
      {
        id: 'quality-presets',
        label: 'Per-service quality presets',
        description: 'Apply one quality target to all connected services at once',
        keywords: ['preset', 'presets', 'quality target', 'inherit'],
      },
      {
        id: 'quality-per-service',
        label: 'Quality Caps (Per Service)',
        description: 'Maximum quality each streaming service may request',
        keywords: ['caps', 'per service', 'max quality', 'qobuz', 'tidal'],
      },
      {
        id: 'quality-fallback',
        label: 'Service & Quality Fallback Policy',
        description: 'Choose whether to try another service/lower quality or skip unavailable tracks',
        keywords: ['fallback', 'downgrade', 'skip', 'unavailable', 'strict'],
      },
    ],
  },
  {
    id: 'metadata',
    group: 'media',
    name: 'Metadata & Tags',
    icon: ICONS.settings.metadata,
    desc: 'Tagging sources and rules',
    keywords: ['tags', 'templates', 'musicbrainz', 'mbdump', 'offline catalog', 'cover art', 'artwork', 'tagging'],
    sections: [
      {
        id: 'metadata-sources',
        label: 'Metadata Sources',
        description: 'Enable MusicBrainz ISRC lookups and Last.fm genre/mood tags',
        keywords: ['musicbrainz', 'isrc', 'enrichment', 'genre', 'mood'],
      },
      {
        id: 'metadata-offline-mb',
        label: 'Offline MusicBrainz Catalog',
        description: 'Import a local MusicBrainz dump archive for offline enrichment',
        keywords: ['mbdump', 'offline catalog', 'musicbrainz', 'archive', 'tar'],
      },
      {
        id: 'metadata-tagging',
        label: 'Tagging Behavior',
        description: 'Overwrite rules, custom tag preservation, enriched writes, and multi-value separator',
        keywords: ['overwrite', 'preserve', 'custom tags', 'enriched tags', 'separator', 'multi-value'],
      },
      {
        id: 'metadata-symfonium',
        label: 'Symfonium-Specific Tags',
        description: 'Write RELEASETYPE, LABEL, WORK, COMPOSER, and MusicBrainz ID Vorbis tags',
        keywords: ['symfonium', 'releasetype', 'label', 'work', 'composer', 'vorbis'],
      },
      {
        id: 'metadata-custom-tags',
        label: 'Custom App Tags',
        description: 'Write Syncify audit tags such as download source, date, and quality score',
        keywords: ['download_source', 'download_date', 'quality score', 'audit tags'],
      },
      {
        id: 'metadata-scoring',
        label: 'Metadata Quality Scoring',
        description: 'Adjust completeness weights for album, ISRC, MusicBrainz ID, cover, year, and genre',
        keywords: ['scoring', 'weights', 'completeness', 'cover art', 'year'],
      },
      {
        id: 'metadata-enrichment',
        label: 'Enrich Existing Library',
        description: 'Run incremental metadata enrichment on existing tracks',
        keywords: ['enrich', 'incremental', 'revalidate', 'missing metadata'],
      },
      {
        id: 'metadata-bpm',
        label: 'Local BPM & TEMPO Analysis',
        description: 'Analyze BPM and tempo locally and enable automatic BPM analysis on download',
        keywords: ['bpm', 'tempo', 'rhythm', 'beats', 'analyze bpm', 'confidence'],
      },
    ],
  },
  {
    id: 'lyrics',
    group: 'media',
    name: 'Lyrics',
    icon: ICONS.settings.lyrics,
    desc: 'Lyrics providers and storage',
    keywords: ['lrc', 'ttml', 'synced', 'karaoke', 'providers', 'sidecar'],
    sections: [
      {
        id: 'lyrics-sources',
        label: 'Lyrics Sources (Priority Order)',
        description: 'Enable and reorder lyrics providers for manual search and auto-fetch',
        keywords: ['providers', 'sources', 'priority', 'karaoke', 'syllable'],
      },
      {
        id: 'lyrics-preferences',
        label: 'Lyrics Preferences',
        description: 'Minimum sync level and preferred lyrics language',
        keywords: ['sync level', 'synced', 'language', 'unsynced', 'line', 'word'],
      },
      {
        id: 'lyrics-storage',
        label: 'Lyrics storage',
        description: 'Storage format (.lrc sidecar or embedded tags) and auto-fetch on import',
        keywords: ['lrc', 'ttml', 'sidecar', 'storage format', 'auto-fetch'],
      },
      {
        id: 'lyrics-tidal',
        label: 'Tidal lyrics',
        description: 'Use Tidal native lyrics when downloading from Tidal',
        keywords: ['tidal', 'native lyrics'],
      },
      {
        id: 'lyrics-retry',
        label: 'Retry Behavior',
        description: 'Retry failed lyrics lookups on a background schedule',
        keywords: ['retry', 'failed lookups', 'frequency'],
      },
      {
        id: 'lyrics-credentials',
        label: 'Source Credentials',
        description: 'Encrypted optional credentials and source probes for lyrics providers',
        keywords: ['credentials', 'token', 'api key', 'probe', 'musixmatch', 'genius'],
      },
    ],
  },
  // #197 (SB02): la pestaña «Duplicates» se oculta — sus ajustes carecían de
  // lector; reapertura en docs/auditoria/matriz-ajustes.md.
  {
    id: 'processing',
    group: 'media',
    name: 'Audio Processing',
    icon: ICONS.settings.processing,
    desc: 'Output device, normalization, EQ and crossfade',
    keywords: ['output device', 'audio device', 'dac', 'speakers', 'headphones', 'sink', 'replaygain', 'normalization', 'dsp', 'equalizer', 'crossfade'],
    sections: [
      {
        id: 'processing-output-device',
        label: 'Output Device',
        description: 'Route playback to System Default or a specific audio interface / USB DAC',
        keywords: ['output device', 'audio device', 'dac', 'speakers', 'headphones', 'sink', 'playback'],
      },
      {
        id: 'processing-embedding',
        label: 'Embedding & Tags',
        description: 'Embed lyrics and album artwork inside downloaded audio files',
        keywords: ['embed lyrics', 'embed artwork', 'cover art', 'metadata_block_picture'],
      },
      {
        id: 'processing-replaygain',
        label: 'ReplayGain & Normalization',
        description: 'Write track or album ReplayGain tags and set target loudness in LUFS',
        keywords: ['replaygain', 'normalization', 'lufs', 'loudness', 'volume'],
      },
      {
        id: 'processing-playback-gain',
        label: 'Playback gain',
        description: 'Level playback volume using ReplayGain tags or dynamic AGC',
        keywords: ['playback gain', 'agc', 'dynamic leveling', 'replaygain', 'lufs'],
      },
      {
        id: 'processing-equalizer',
        label: 'Equalizer',
        description: 'Shape playback with 10-band presets or custom parametric EQ bands',
        keywords: ['equalizer', 'eq', 'parametric', 'dsp', 'bands', 'frequency', 'preset'],
      },
      {
        id: 'processing-crossfade',
        label: 'Crossfade',
        description: 'Blend consecutive tracks or keep gapless playback at 0 s',
        keywords: ['crossfade', 'gapless', 'transition', 'fade'],
      },
    ],
  },
  {
    id: 'downloads',
    group: 'sync',
    name: 'Downloads & Output',
    icon: ICONS.settings.downloads,
    desc: 'Auto-download favorites, sidecars, silence trim, and rejected downloads',
    keywords: ['downloads', 'output', 'auto-download', 'favorites', 'sidecar', 'sidecars', 'symfonium', 'silence', 'trim', 'rejected'],
    sections: [
      {
        id: 'downloads-favorites',
        label: 'Favorites',
        description: 'Automatically queue new favorite tracks for download after favorites sync',
        keywords: ['auto-download', 'auto download', 'favorites', 'favourites', 'queue'],
      },
      {
        id: 'downloads-sidecars',
        label: 'Download sidecars',
        description: 'Toggle .lrc, cover artwork, animated cover, booklet, artist sidecars, and Symfonium preset',
        keywords: ['sidecar', 'sidecars', 'symfonium', 'animated cover', 'webp', 'booklet', 'cover.jpg', 'artist sidecars', 'skip when embedded'],
      },
      {
        id: 'downloads-silence',
        label: 'Silence in downloads',
        description: 'Trim digital silence at track start/end and find previously trimmed songs',
        keywords: ['silence', 'trim', 'digital silence', 'trimmed', 'cut'],
      },
      {
        id: 'downloads-rejected',
        label: 'Rejected downloads',
        description: 'Manage retention limits and delete files that failed download verification',
        keywords: ['rejected', 'verification', 'quarantine', 'failed files', 'retention', 'delete rejected'],
      },
    ],
  },
  {
    id: 'folders',
    group: 'sync',
    name: 'Folder Structure',
    icon: ICONS.settings.folders,
    desc: 'Naming templates and organization',
    keywords: ['organization', 'naming', 'templates', 'directories', 'files'],
    sections: [
      {
        id: 'folders-templates',
        label: 'Folder & File Naming Structure',
        description: 'Preset templates, folder/file template editor, variables, and live path preview',
        keywords: ['templates', 'preset', 'symfonium', 'variables', 'path preview', 'directories', 'naming'],
      },
      {
        id: 'folders-rules',
        label: 'File Naming Rules',
        description: 'Artist separator, space replacement character, and max path length',
        keywords: ['artist separator', 'spaces', 'replace spaces', 'max path length', 'filenames', 'rules'],
      },
    ],
  },
  {
    id: 'sync',
    group: 'sync',
    name: 'Sync & Scheduling',
    icon: ICONS.settings.sync,
    desc: 'Auto-sync and intervals',
    keywords: ['auto-sync', 'schedule', 'interval', 'background'],
    sections: [
      {
        id: 'sync-per-service',
        label: 'Per-Service Sync Settings',
        description: 'Choose whether each service syncs favorites, playlists, and saved albums',
        keywords: ['per-service', 'favorites', 'playlists', 'saved albums', 'sync'],
      },
      {
        id: 'sync-downloads',
        label: 'Download Scheduling',
        description: 'Parallel download concurrency (threads) and delay between downloads',
        keywords: ['concurrency', 'concurrent', 'threads', 'parallel', 'rate limit', 'delay'],
      },
      {
        id: 'sync-automatic',
        label: 'Automatic Sync',
        description: 'Background scheduler, metered network and low-battery pauses, and schedules',
        keywords: ['auto-sync', 'scheduler', 'interval', 'metered', 'battery', 'pause', 'background'],
      },
    ],
  },
  {
    id: 'scrobbling',
    group: 'sync',
    name: 'Scrobbling',
    icon: ICONS.settings.scrobbling,
    desc: 'Last.fm and ListenBrainz playback tracking',
    keywords: ['scrobble', 'scrobbling', 'last.fm', 'lastfm', 'listenbrainz', 'listening history', 'now playing', 'queue'],
    sections: [
      {
        id: 'scrobbling-lastfm',
        label: 'Last.fm',
        description: 'Connect Last.fm API credentials, toggle scrobbling, and manage offline queue',
        keywords: ['last.fm', 'lastfm', 'scrobble', 'api key', 'oauth', 'now playing', 'queue'],
      },
      {
        id: 'scrobbling-listenbrainz',
        label: 'ListenBrainz',
        description: 'Connect ListenBrainz user token, toggle scrobbling, and manage offline queue',
        keywords: ['listenbrainz', 'scrobble', 'user token', 'listening history', 'playing-now', 'queue'],
      },
    ],
  },
  {
    id: 'backup',
    group: 'sync',
    name: 'Backup & Restore',
    icon: ICONS.settings.backup,
    desc: 'Export & import full library backups',
    keywords: ['export', 'import', 'backup', 'restore', 'database'],
    sections: [
      {
        id: 'backup-export',
        label: 'Export Library Backup',
        description: 'Export library, favorites, playlists, settings, and accounts to JSON',
        keywords: ['export', 'backup', 'json', 'portable'],
      },
      {
        id: 'backup-import',
        label: 'Import Library Backup',
        description: 'Restore library, settings, and accounts from a Syncify backup file',
        keywords: ['import', 'restore', 'backup', 'rollback'],
      },
      {
        id: 'backup-integrity',
        label: 'On-Disk File Integrity & Reconciliation',
        description: 'Audit and reconcile audio files on disk with Syncify library records',
        keywords: ['reconcile', 'reconciliation', 'integrity', 'orphaned', 'physical library', 'audit', 'dry run'],
      },
    ],
  },
  {
    id: 'advanced',
    group: 'core',
    name: 'Advanced',
    icon: ICONS.settings.advanced,
    desc: 'Database, networking, and debug',
    keywords: ['database', 'network', 'proxy', 'debug', 'logs', 'reset'],
    sections: [
      {
        id: 'advanced-logging',
        label: 'Logging',
        description: 'Configure log level and writing application logs to file',
        keywords: ['logging', 'logs', 'log level', 'log to file'],
      },
      {
        id: 'advanced-network',
        label: 'Network',
        description: 'Configure retry count and retry delay for network requests',
        keywords: ['network', 'retries', 'retry delay', 'proxy'],
      },
      {
        id: 'advanced-debug',
        label: 'Debug',
        description: 'Run diagnostics, batch health check, vacuum database, and reset tab',
        keywords: ['debug', 'diagnostics', 'health check', 'vacuum', 'database', 'sqlite', 'reset'],
      },
      {
        id: 'advanced-repairs',
        label: 'Library Repairs',
        description: 'Dry-run tools for Tidal repair, track version disambiguation, and UUID rename revert',
        keywords: ['repair', 'repairs', 'tidal repair', 'disambiguation', 'rename', 'uuid', 'maintenance'],
      },
      {
        id: 'advanced-reports',
        label: 'Reports & Feedback',
        description: 'Save local bug reports and feature feedback files',
        keywords: ['report', 'bug report', 'feedback'],
      },
    ],
  },
]

export function matchesSectionSearch(section: SettingsSection, normalizedQuery: string): boolean {
  if (!normalizedQuery) return false
  if (section.label.toLowerCase().includes(normalizedQuery)) return true
  if (section.description.toLowerCase().includes(normalizedQuery)) return true
  return section.keywords.some(kw => kw.toLowerCase().includes(normalizedQuery))
}

export function getMatchingSections(category: SettingsCategory, normalizedQuery: string): SettingsSection[] {
  if (!normalizedQuery) return []
  return category.sections.filter(section => matchesSectionSearch(section, normalizedQuery))
}

export function matchesCategorySearch(category: SettingsCategory, normalizedQuery: string): boolean {
  if (!normalizedQuery) return true
  if (category.name.toLowerCase().includes(normalizedQuery)) return true
  if (category.desc.toLowerCase().includes(normalizedQuery)) return true
  if (category.keywords.some(kw => kw.toLowerCase().includes(normalizedQuery))) return true
  return category.sections.some(section => matchesSectionSearch(section, normalizedQuery))
}

export function getCategorySearchKeywords(category: SettingsCategory): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  const add = (value: string) => {
    const trimmed = value.trim()
    if (!trimmed) return
    const key = trimmed.toLowerCase()
    if (seen.has(key)) return
    seen.add(key)
    out.push(trimmed)
  }
  for (const kw of category.keywords) add(kw)
  for (const section of category.sections) {
    add(section.label)
    for (const kw of section.keywords) add(kw)
  }
  return out
}

/**
 * Canonical registry of Settings categories shared by SettingsView and CommandPalette.
 */
import { ICONS, type IconName } from '@/design/icons'

export type SettingsCategoryGroup = 'all' | 'core' | 'media' | 'sync'

export interface SettingsCategory {
  id: string
  group: Exclude<SettingsCategoryGroup, 'all'>
  name: string
  icon: IconName
  desc: string
  keywords: string[]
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
  },
  {
    id: 'appearance',
    group: 'core',
    name: 'Appearance',
    icon: ICONS.settings.appearance,
    desc: 'Color themes, interface tint and WebKit rendering',
    keywords: ['theme', 'dark', 'light', 'colors', 'tint', 'webkit', 'rendering', 'ui'],
  },
  {
    id: 'services',
    group: 'sync',
    name: 'Services & Priorities',
    icon: ICONS.settings.services,
    desc: 'Manage connections and download order',
    keywords: ['accounts', 'connected accounts', 'providers', 'priority', 'download order', 'streaming'],
  },
  {
    id: 'quality',
    group: 'media',
    name: 'Audio Quality',
    icon: ICONS.settings.quality,
    desc: 'Format preferences and limits',
    keywords: ['flac', 'mp3', 'bitrate', 'format', 'lossless', 'hi-res', 'quality'],
  },
  {
    id: 'metadata',
    group: 'media',
    name: 'Metadata & Tags',
    icon: ICONS.settings.metadata,
    desc: 'Tagging sources and rules',
    keywords: ['tags', 'templates', 'musicbrainz', 'mbdump', 'offline catalog', 'cover art', 'artwork', 'tagging'],
  },
  {
    id: 'lyrics',
    group: 'media',
    name: 'Lyrics',
    icon: ICONS.settings.lyrics,
    desc: 'Lyrics providers and storage',
    keywords: ['lrc', 'ttml', 'synced', 'karaoke', 'providers', 'sidecar'],
  },
  // #197 (SB02): la pestaña «Duplicates» se oculta — sus ajustes carecían de
  // lector; reapertura en docs/auditoria/matriz-ajustes.md.
  {
    id: 'processing',
    group: 'media',
    name: 'Audio Processing',
    icon: ICONS.settings.processing,
    desc: 'Output device, normalization, EQ and crossfade',
    keywords: ['output device', 'audio device', 'dac', 'speakers', 'headphones', 'sink', 'replaygain', 'normalization', 'transcoding', 'ffmpeg', 'dsp', 'equalizer', 'crossfade'],
  },
  {
    id: 'folders',
    group: 'sync',
    name: 'Folder Structure',
    icon: ICONS.settings.folders,
    desc: 'Naming templates and organization',
    keywords: ['organization', 'naming', 'templates', 'directories', 'files'],
  },
  {
    id: 'sync',
    group: 'sync',
    name: 'Sync & Scheduling',
    icon: ICONS.settings.sync,
    desc: 'Auto-sync and intervals',
    keywords: ['auto-sync', 'schedule', 'interval', 'background'],
  },
  {
    id: 'scrobbling',
    group: 'sync',
    name: 'Scrobbling',
    icon: ICONS.settings.scrobbling,
    desc: 'Last.fm and ListenBrainz playback tracking',
    keywords: ['scrobble', 'scrobbling', 'last.fm', 'lastfm', 'listenbrainz', 'listening history', 'now playing', 'queue'],
  },
  {
    id: 'backup',
    group: 'sync',
    name: 'Backup & Restore',
    icon: ICONS.settings.backup,
    desc: 'Export & import full library backups',
    keywords: ['export', 'import', 'backup', 'restore', 'database'],
  },
  {
    id: 'advanced',
    group: 'core',
    name: 'Advanced',
    icon: ICONS.settings.advanced,
    desc: 'Database, networking, and debug',
    keywords: ['database', 'network', 'proxy', 'debug', 'logs', 'reset'],
  },
]

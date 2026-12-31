/**
 * Unit tests for StatusIndicator and non-color status cues across
 * AppHeader, SettingsMetadata, and LibraryView album grid cards
 * (WCAG 2.2 SC 1.4.1 Use of Color & SC 1.3.1 Info and Relationships).
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import { StatusIndicator, STATUS_TONE_ICONS, type StatusTone } from '@/components/ui'
import AppHeader from '@/components/shell/AppHeader.vue'
import AudioOutputDeviceSwitcher from '@/components/player/AudioOutputDeviceSwitcher.vue'
import SettingsMetadata from '@/views/settings/SettingsMetadata.vue'
import { useAudioOutputDevices } from '@/composables/useAudioOutputDevices'
import { ICONS } from '@/design/icons'
import { useToast } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn(), forward: vi.fn() }),
  useRoute: () => ({ path: '/dashboard', query: {}, params: {}, meta: {} }),
}))

describe('StatusIndicator', () => {
  it('maps every status tone to a distinct Material Symbol from ICONS.status', () => {
    const tones: StatusTone[] = ['ok', 'warn', 'error', 'info', 'neutral']
    const icons = tones.map((tone) => STATUS_TONE_ICONS[tone])
    expect(new Set(icons).size).toBe(tones.length)
    expect(STATUS_TONE_ICONS).toEqual({
      ok: ICONS.status.success,
      warn: ICONS.status.warning,
      error: ICONS.status.error,
      info: ICONS.status.info,
      neutral: ICONS.status.offline,
    })
  })

  it('renders visible status text with a decorative icon by default', () => {
    const wrapper = mount(StatusIndicator, {
      props: { tone: 'warn', label: 'Needs attention' },
    })

    expect(wrapper.attributes('data-status-tone')).toBe('warn')
    expect(wrapper.attributes('role')).toBeUndefined()
    expect(wrapper.attributes('aria-label')).toBeUndefined()
    expect(wrapper.get('.status-indicator__label').text()).toBe('Needs attention')
    const icon = wrapper.get('.app-icon')
    expect(icon.text()).toBe(ICONS.status.warning)
    expect(icon.attributes('aria-hidden')).toBe('true')
  })

  it('exposes role="img" and aria-label when showLabel is false', () => {
    const wrapper = mount(StatusIndicator, {
      props: { tone: 'ok', label: 'Connected', showLabel: false },
    })

    expect(wrapper.attributes('role')).toBe('img')
    expect(wrapper.attributes('aria-label')).toBe('Connected')
    expect(wrapper.attributes('title')).toBe('Connected')
    expect(wrapper.find('.status-indicator__label').exists()).toBe(false)
    expect(wrapper.get('.app-icon').attributes('aria-hidden')).toBe('true')
  })

  it('supports overriding the icon while preserving tone and label', () => {
    const wrapper = mount(StatusIndicator, {
      props: { tone: 'info', label: 'Queued', icon: ICONS.status.scheduled },
    })

    expect(wrapper.get('.app-icon').text()).toBe(ICONS.status.scheduled)
    expect(wrapper.get('.status-indicator__label').text()).toBe('Queued')
  })
})

describe('AppHeader unread notification badge', () => {
  beforeEach(() => {
    resetMocks()
    useToast().clearAllHistory()
  })

  afterEach(() => {
    useToast().clearAllHistory()
  })

  it('renders an Unread AppBadge for unread notifications and hides it once read', async () => {
    const toast = useToast()
    toast.info('Sync finished', '42 tracks imported')

    const wrapper = mount(AppHeader, {
      props: { overlay: false, navOpen: false },
      global: {
        stubs: {
          RouterLink: { props: ['to'], template: '<a :href="to"><slot /></a>' },
        },
      },
    })

    await wrapper.get('.notification-bell-btn').trigger('click')
    await nextTick()

    const badge = wrapper.get('[data-testid="notification-unread-badge"]')
    expect(badge.text().trim()).toBe('Unread')

    toast.markAllAsRead()
    await nextTick()
    expect(wrapper.find('[data-testid="notification-unread-badge"]').exists()).toBe(false)
  })
})

describe('SettingsMetadata enrichment status indicators', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((cmd) => {
      if (cmd === 'get_metadata_preferences') {
        return {
          enable_musicbrainz: true,
          enable_lastfm: false,
          enable_acoustid: false,
          overwrite_on_reimport: false,
          preserve_custom_tags: true,
          write_enriched_tags_to_downloads: false,
          write_enriched_tags_to_external: false,
          multi_value_separator: ';',
          write_releasetype: true,
          write_label: true,
          write_work_composer: false,
          write_mb_ids: true,
          write_replaygain: false,
          weight_album: 1,
          weight_isrc: 1,
          weight_mb_id: 1,
          weight_cover: 1,
          weight_year: 1,
          weight_genre: 1,
        }
      }
      if (cmd === 'preview_library_enrichment') {
        return {
          totalTracks: 4,
          totalEligible: 4,
          totalComplete: 1,
          totalSkippedPrecedence: 1,
          availableSources: ['musicbrainz'],
          mode: 'incomplete_only',
        }
      }
      if (cmd === 'get_library_enrichment_status') {
        return {
          jobId: 'job-12345678',
          status: 'completed',
          mode: 'incomplete_only',
          totalTracks: 4,
          processedTracks: 4,
          persistedTracks: 1,
          partialTracks: 0,
          skippedCompleteTracks: 1,
          skippedPrecedenceTracks: 1,
          failedTracks: 1,
          startedAt: '2026-12-27T00:00:00Z',
          completedAt: '2026-12-27T00:01:00Z',
          items: [
            {
              trackId: 1,
              trackTitle: 'Updated Track',
              artistName: 'Artist A',
              requestedFields: ['genre'],
              modifiedFields: ['genre'],
              previousProvenance: {},
              newProvenance: {},
              provider: 'musicbrainz',
              confidence: 0.95,
              status: 'persisted',
              errorMessage: null,
            },
            {
              trackId: 2,
              trackTitle: 'Complete Track',
              artistName: 'Artist B',
              requestedFields: [],
              modifiedFields: [],
              previousProvenance: {},
              newProvenance: {},
              provider: 'musicbrainz',
              confidence: 1,
              status: 'skipped_complete',
              errorMessage: null,
            },
            {
              trackId: 3,
              trackTitle: 'Protected Track',
              artistName: 'Artist C',
              requestedFields: ['genre'],
              modifiedFields: [],
              previousProvenance: {},
              newProvenance: {},
              provider: 'musicbrainz',
              confidence: 0.8,
              status: 'skipped_precedence',
              errorMessage: null,
            },
            {
              trackId: 4,
              trackTitle: 'Broken Track',
              artistName: 'Artist D',
              requestedFields: ['genre'],
              modifiedFields: [],
              previousProvenance: {},
              newProvenance: {},
              provider: 'musicbrainz',
              confidence: 0,
              status: 'failed',
              errorMessage: 'timeout',
            },
          ],
        }
      }
      return null
    })
  })

  it('renders distinct StatusIndicator icons and labels for all four enrichment outcomes', async () => {
    const wrapper = mount(SettingsMetadata)
    await flushPromises()

    const statuses = wrapper.findAll('[data-testid="enrichment-item-status"]')
    expect(statuses).toHaveLength(4)
    expect(statuses.map((s) => s.attributes('data-status-tone'))).toEqual(['ok', 'info', 'warn', 'error'])
    expect(statuses.map((s) => s.get('.app-icon').text())).toEqual([
      ICONS.status.success,
      ICONS.status.info,
      ICONS.status.warning,
      ICONS.status.error,
    ])
    expect(statuses.map((s) => s.get('.status-indicator__label').text())).toEqual([
      'Persisted',
      'Skipped (complete)',
      'Skipped (precedence)',
      'Failed',
    ])
  })
})

describe('AudioOutputDeviceSwitcher non-color status cues', () => {
  const { applyAudioOutputState } = useAudioOutputDevices()

  function resetAudioOutputState() {
    applyAudioOutputState({
      devices: [
        { id: 'default', name: 'Built-in Audio', is_default: true },
        { id: 'usb-dac', name: 'USB DAC', is_default: false },
      ],
      selected_device_id: null,
      selected_device_name: null,
      active_device_id: 'default',
      active_device_name: 'Built-in Audio',
      using_default: true,
      fallback_reason: null,
    })
  }

  beforeEach(() => {
    resetMocks()
    resetAudioOutputState()
  })

  afterEach(() => {
    resetAudioOutputState()
  })

  it('renders no status glyph and announces default device when using system default', () => {
    const wrapper = mount(AudioOutputDeviceSwitcher, {
      props: { variant: 'sidebar', testIdPrefix: 'sidebar-output' },
    })

    const trigger = wrapper.get('[data-testid="sidebar-output-trigger"]')
    expect(trigger.attributes('aria-label')).toBe('Audio output: Built-in Audio (System Default)')
    expect(wrapper.find('[data-testid="sidebar-output-status-fallback"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="sidebar-output-status-custom"]').exists()).toBe(false)
  })

  it('renders a distinct check glyph and custom device label when a non-default device is active', () => {
    applyAudioOutputState({
      devices: [
        { id: 'default', name: 'Built-in Audio', is_default: true },
        { id: 'usb-dac', name: 'USB DAC', is_default: false },
      ],
      selected_device_id: 'usb-dac',
      selected_device_name: 'USB DAC',
      active_device_id: 'usb-dac',
      active_device_name: 'USB DAC',
      using_default: false,
      fallback_reason: null,
    })

    const wrapper = mount(AudioOutputDeviceSwitcher, {
      props: { variant: 'statusbar', testIdPrefix: 'statusbar-output' },
    })

    const trigger = wrapper.get('[data-testid="statusbar-output-trigger"]')
    expect(trigger.attributes('aria-label')).toBe('Audio output: USB DAC (custom device)')
    expect(trigger.attributes('title')).toBe('Audio output: USB DAC (custom device)')
    expect(wrapper.find('[data-testid="statusbar-output-status-fallback"]').exists()).toBe(false)
    const customBadge = wrapper.get('[data-testid="statusbar-output-status-custom"]')
    expect(customBadge.attributes('aria-hidden')).toBe('true')
    expect(customBadge.get('.app-icon').text()).toBe(ICONS.status.check)
  })

  it('renders a distinct warning glyph and fallback label when fallbackReason is active', () => {
    applyAudioOutputState({
      devices: [{ id: 'default', name: 'Built-in Audio', is_default: true }],
      selected_device_id: 'usb-dac',
      selected_device_name: 'USB DAC',
      active_device_id: 'default',
      active_device_name: 'Built-in Audio',
      using_default: true,
      fallback_reason: 'Selected device disconnected; using system default.',
    })

    const wrapper = mount(AudioOutputDeviceSwitcher, {
      props: { variant: 'fullscreen', testIdPrefix: 'fullscreen-output' },
    })

    const trigger = wrapper.get('[data-testid="fullscreen-output-trigger"]')
    expect(trigger.attributes('aria-label')).toBe('Audio output: Built-in Audio (System Default) (fallback active)')
    expect(trigger.attributes('title')).toBe('Audio output: Built-in Audio (System Default) (fallback active)')
    expect(wrapper.find('[data-testid="fullscreen-output-status-custom"]').exists()).toBe(false)
    const fallbackBadge = wrapper.get('[data-testid="fullscreen-output-status-fallback"]')
    expect(fallbackBadge.attributes('aria-hidden')).toBe('true')
    expect(fallbackBadge.get('.app-icon').text()).toBe(ICONS.status.warning)
  })
})

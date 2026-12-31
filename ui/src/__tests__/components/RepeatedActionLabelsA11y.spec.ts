import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import EdicionesDePista from '@/components/EdicionesDePista.vue'
import PlaylistDuplicatesDialog from '@/components/PlaylistDuplicatesDialog.vue'
import PlaylistMergedSources from '@/components/PlaylistMergedSources.vue'
import SmartRuleGroupEditor from '@/components/playlists/SmartRuleGroupEditor.vue'
import SettingsSync from '@/views/settings/SettingsSync.vue'
import type { PlaylistDuplicateCandidate, SmartPlaylistRuleGroup } from '@/api/types'
import type { PlaylistListItem } from '@/utils/playlistCatalog'

describe('Repeated action labels — WCAG 2.2 SC 2.4.4 / 2.4.6 / 2.5.3 / 4.1.2', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('EdicionesDePista scopes Confirm and Dismiss to album and service with visible-label prefixes', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'ediciones_de_pista') {
        return [
          {
            item_id: 1,
            service: 'spotify',
            service_track_id: 'sp-1',
            album: 'Greatest Hits',
            validation_status: 'pending',
          },
          {
            item_id: 2,
            service: 'qobuz',
            service_track_id: 'qb-2',
            album: null,
            validation_status: 'verified',
          },
        ]
      }
      return null
    })

    const wrapper = mount(EdicionesDePista, { props: { trackId: 42 } })
    await flushPromises()
    await wrapper.get('[data-testid="ediciones-toggle"]').trigger('click')

    const confirmBtn = wrapper.get('[data-testid="edicion-confirmar"]')
    expect(confirmBtn.attributes('aria-label')).toBe('Confirm Greatest Hits (Spotify)')
    expect(confirmBtn.attributes('aria-label')?.startsWith(confirmBtn.text().trim())).toBe(true)

    const dismissBtns = wrapper.findAll('[data-testid="edicion-descartar"]')
    expect(dismissBtns).toHaveLength(2)
    expect(dismissBtns[0]!.attributes('aria-label')).toBe('Dismiss Greatest Hits (Spotify)')
    expect(dismissBtns[1]!.attributes('aria-label')).toBe('Dismiss older appearance (Qobuz)')
    for (const btn of dismissBtns) {
      expect(btn.attributes('aria-label')?.startsWith(btn.text().trim())).toBe(true)
    }
  })

  it('PlaylistDuplicatesDialog scopes Separate/Not a duplicate and Merge to other_playlist_name', () => {
    const candidates: PlaylistDuplicateCandidate[] = [
      {
        review_id: 1,
        playlist_id: 50,
        other_playlist_id: 101,
        other_playlist_name: 'Chill Roadtrip',
        other_service_name: 'Spotify',
        other_account_name: 'Personal',
        similarity_permille: 950,
        shared_tracks: 19,
        union_tracks: 20,
        status: 'possible_duplicate',
        only_in_playlist: [],
        only_in_other: [],
        detected_at: '2026-12-31T00:00:00Z',
        decided_at: null,
      },
      {
        review_id: 2,
        playlist_id: 50,
        other_playlist_id: 102,
        other_playlist_name: 'Evening Jazz',
        other_service_name: 'Qobuz',
        other_account_name: 'HiFi',
        similarity_permille: 980,
        shared_tracks: 49,
        union_tracks: 50,
        status: 'merged',
        only_in_playlist: [],
        only_in_other: [],
        detected_at: '2026-12-31T00:00:00Z',
        decided_at: '2026-12-31T01:00:00Z',
      },
    ]

    const wrapper = mount(PlaylistDuplicatesDialog, {
      props: { open: true, candidates },
      global: { stubs: { teleport: true } },
    })

    const dismissPending = wrapper.get('[data-testid="duplicate-dismiss-101"]')
    expect(dismissPending.text().trim()).toBe('Not a duplicate')
    expect(dismissPending.attributes('aria-label')).toBe('Not a duplicate Chill Roadtrip')

    const mergePending = wrapper.get('[data-testid="duplicate-merge-101"]')
    expect(mergePending.text().trim()).toBe('Merge')
    expect(mergePending.attributes('aria-label')).toBe('Merge Chill Roadtrip')

    const dismissMerged = wrapper.get('[data-testid="duplicate-dismiss-102"]')
    expect(dismissMerged.text().trim()).toBe('Separate')
    expect(dismissMerged.attributes('aria-label')).toBe('Separate Evening Jazz')
  })

  it('PlaylistMergedSources renders IconButton with source-scoped label and aria-hidden icon', () => {
    const sources: PlaylistListItem[] = [
      {
        id: 1,
        name: 'Focus Flow (Spotify)',
        track_count: 15,
        serviceKey: 'spotify',
        coverImageUrl: null,
        mosaicTiles: [],
        mergedSources: [],
      } as unknown as PlaylistListItem,
      {
        id: 2,
        name: 'Focus Flow (Tidal)',
        track_count: 16,
        serviceKey: 'tidal',
        coverImageUrl: null,
        mosaicTiles: [],
        mergedSources: [],
      } as unknown as PlaylistListItem,
    ]

    const wrapper = mount(PlaylistMergedSources, {
      props: { sources, selectedId: null },
    })

    const optionButtons = wrapper.findAll('button[aria-label^="Playlist options"]')
    expect(optionButtons).toHaveLength(2)
    expect(optionButtons[0]!.attributes('aria-label')).toBe('Playlist options Focus Flow (Spotify)')
    expect(optionButtons[1]!.attributes('aria-label')).toBe('Playlist options Focus Flow (Tidal)')
    for (const btn of optionButtons) {
      expect(btn.find('[aria-hidden="true"]').exists()).toBe(true)
    }
  })

  it('SmartRuleGroupEditor renders IconButton with field-scoped Remove condition labels', () => {
    const group: SmartPlaylistRuleGroup = {
      match: 'all',
      rules: [
        { field: 'artist', operator: 'contains', value: 'Miles Davis' },
        { field: 'year', operator: 'greaterThanOrEqual', value: '1959' },
      ],
    }

    const wrapper = mount(SmartRuleGroupEditor, {
      props: { modelValue: group },
    })

    const removeButtons = wrapper.findAll('[data-testid="smart-remove-rule"]')
    expect(removeButtons).toHaveLength(2)
    expect(removeButtons[0]!.attributes('aria-label')).toBe('Remove condition Artist')
    expect(removeButtons[1]!.attributes('aria-label')).toBe('Remove condition Release year')
    for (const btn of removeButtons) {
      expect(btn.find('[aria-hidden="true"]').exists()).toBe(true)
    }
  })

  it('SettingsSync scopes scheduled template buttons and RouterLinks to template.name', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_sync_scheduler_state') {
        return {
          global_paused: false,
          auto_sync_enabled: true,
          pause_causes: [],
          templates: [
            {
              template_id: 1,
              name: 'Daily Favorites Sync',
              source: 'spotify',
              destination: 'qobuz',
              cadence: 'daily',
              paused: false,
              needs_reauth: true,
              last_failure: null,
              next_run: '2026-12-31T18:00:00Z',
            },
            {
              template_id: 2,
              name: 'Weekly Playlists',
              source: 'tidal',
              destination: 'local',
              cadence: 'weekly',
              paused: true,
              needs_reauth: false,
              last_failure: null,
              next_run: null,
            },
          ],
        }
      }
      if (cmd === 'get_sync_settings') {
        return { auto_sync_enabled: true, delay_between_items_ms: 0, pause_on_metered: false, pause_on_low_battery: false }
      }
      if (cmd === 'get_service_sync_settings') return []
      if (cmd === 'get_download_settings') return { max_concurrency: 3 }
      return null
    })

    const wrapper = mount(SettingsSync, {
      global: {
        stubs: {
          DownloadConcurrencySection: true,
          RouterLink: {
            props: ['to'],
            template: '<a v-bind="$attrs"><slot /></a>',
          },
        },
      },
    })
    await flushPromises()
    await flushPromises()

    const reconnect = wrapper.get('[data-testid="scheduler-template-reconnect"]')
    expect(reconnect.attributes('aria-label')).toBe('Reconnect in Accounts Daily Favorites Sync')
    expect(reconnect.attributes('aria-label')?.startsWith(reconnect.text().trim())).toBe(true)

    const runBtns = wrapper.findAll('[data-testid="scheduler-template-run"]')
    expect(runBtns[0]!.attributes('aria-label')).toBe('Run now Daily Favorites Sync')
    expect(runBtns[1]!.attributes('aria-label')).toBe('Run now Weekly Playlists')

    const toggleBtns = wrapper.findAll('[data-testid="scheduler-template-toggle"]')
    expect(toggleBtns[0]!.text().trim()).toBe('Pause')
    expect(toggleBtns[0]!.attributes('aria-label')).toBe('Pause Daily Favorites Sync')
    expect(toggleBtns[1]!.text().trim()).toBe('Resume')
    expect(toggleBtns[1]!.attributes('aria-label')).toBe('Resume Weekly Playlists')

    const editLinks = wrapper.findAll('[data-testid="scheduler-template-edit"]')
    expect(editLinks[0]!.attributes('aria-label')).toBe('Edit in Migration Daily Favorites Sync')
    expect(editLinks[1]!.attributes('aria-label')).toBe('Edit in Migration Weekly Playlists')

    const deleteBtns = wrapper.findAll('[data-testid="scheduler-template-delete"]')
    expect(deleteBtns[0]!.attributes('aria-label')).toBe('Delete Daily Favorites Sync')
    expect(deleteBtns[1]!.attributes('aria-label')).toBe('Delete Weekly Playlists')
  })
})

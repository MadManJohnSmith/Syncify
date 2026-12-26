import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import PlaylistView from '@/views/PlaylistView.vue'
import { mockInvoke, resetMocks } from '../setup'

const basePlaylist = {
  id: 1,
  name: 'Road Trip',
  track_count: 3,
  is_favorite: false,
  account_id: 1,
}

function makeTracksPage(tracks: Array<{ id: number; position: number; title: string }>, hasMore = false, total?: number) {
  return {
    tracks: tracks.map(t => ({
      ...t,
      artist_name: 'Artist',
      album_name: 'Album',
      duration_ms: 180000,
    })),
    total: total ?? tracks.length,
    offset: 0,
    limit: 500,
    has_more: hasMore,
  }
}

async function openPlaylist(wrapper: ReturnType<typeof mount>) {
  await flushPromises()
  const item = wrapper.findAll('.group').find(el => el.text().includes('Road Trip'))
  expect(item).toBeDefined()
  await item!.trigger('click')
  await flushPromises()
}

describe('PlaylistView — accessible track reordering', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  it('reorders tracks with single-pointer Move up/down buttons, enforces boundaries, keeps focus, and announces status', async () => {
    const reorderPayloads: Array<{ playlistId: number; positions: Array<{ trackId: number; newPosition: number }> }> = []

    mockInvoke((cmd, args) => {
      if (cmd === 'get_playlists') return [basePlaylist]
      if (cmd === 'get_local_playlist_tracks') {
        return makeTracksPage([
          { id: 301, position: 0, title: 'Alpha' },
          { id: 302, position: 1, title: 'Beta' },
          { id: 303, position: 2, title: 'Gamma' },
        ])
      }
      if (cmd === 'reorder_playlist_tracks') {
        reorderPayloads.push(args as any)
        return null
      }
      return null
    })

    const wrapper = mount(PlaylistView, { attachTo: document.body })
    await openPlaylist(wrapper)

    // Boundary disabling: first track cannot move up; last track cannot move down.
    expect(wrapper.get('button[aria-label="Move Alpha up"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('button[aria-label="Move Alpha down"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.get('button[aria-label="Move Gamma up"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.get('button[aria-label="Move Gamma down"]').attributes('disabled')).toBeDefined()

    // Single-pointer click moves Beta up to position 1 (index 0).
    await wrapper.get('button[aria-label="Move Beta up"]').trigger('click')
    await flushPromises()

    expect(reorderPayloads).toHaveLength(1)
    expect(reorderPayloads[0]).toEqual({
      playlistId: 1,
      positions: [
        { trackId: 302, newPosition: 0 },
        { trackId: 301, newPosition: 1 },
        { trackId: 303, newPosition: 2 },
      ],
    })

    // Beta is now first, so Move Beta up is disabled and focus fell back to Move Beta down.
    expect(wrapper.get('button[aria-label="Move Beta up"]').attributes('disabled')).toBeDefined()
    const betaDown = wrapper.get('button[aria-label="Move Beta down"]').element
    expect(document.activeElement).toBe(betaDown)

    const status = wrapper.get('[data-testid="playlist-reorder-status"]')
    expect(status.attributes('role')).toBe('status')
    expect(status.text()).toBe('Moved Beta to position 1 of 3')

    wrapper.unmount()
  })

  it('reorders tracks via Alt+ArrowDown and Alt+ArrowUp while preserving focus on the moved row', async () => {
    const reorderPayloads: Array<{ playlistId: number; positions: Array<{ trackId: number; newPosition: number }> }> = []

    mockInvoke((cmd, args) => {
      if (cmd === 'get_playlists') return [basePlaylist]
      if (cmd === 'get_local_playlist_tracks') {
        return makeTracksPage([
          { id: 301, position: 0, title: 'Alpha' },
          { id: 302, position: 1, title: 'Beta' },
          { id: 303, position: 2, title: 'Gamma' },
        ])
      }
      if (cmd === 'reorder_playlist_tracks') {
        reorderPayloads.push(args as any)
        return null
      }
      return null
    })

    const wrapper = mount(PlaylistView, { attachTo: document.body })
    await openPlaylist(wrapper)

    const firstRow = wrapper.get('.track-row[data-track-id="301"]')
    expect(firstRow.attributes('aria-keyshortcuts')).toBe('Alt+ArrowUp Alt+ArrowDown')
    ;(firstRow.element as HTMLElement).focus()

    await firstRow.trigger('keydown', { key: 'ArrowDown', altKey: true })
    await flushPromises()

    expect(reorderPayloads).toHaveLength(1)
    expect(reorderPayloads[0].positions).toEqual([
      { trackId: 302, newPosition: 0 },
      { trackId: 301, newPosition: 1 },
      { trackId: 303, newPosition: 2 },
    ])

    const movedRow = wrapper.get('.track-row[data-row-key="301:p1"]')
    expect(document.activeElement).toBe(movedRow.element)
    expect(wrapper.get('[data-testid="playlist-reorder-status"]').text()).toBe(
      'Moved Alpha to position 2 of 3',
    )

    wrapper.unmount()
  })

  it('respects the full-playlist guard and does not reorder when remaining pages fail to load', async () => {
    const reorderCalls: unknown[] = []

    mockInvoke((cmd, args) => {
      if (cmd === 'get_playlists') return [{ ...basePlaylist, track_count: 5 }]
      if (cmd === 'get_local_playlist_tracks') {
        const offset = (args as { offset?: number } | undefined)?.offset ?? 0
        if (offset === 0) {
          return makeTracksPage(
            [
              { id: 301, position: 0, title: 'Alpha' },
              { id: 302, position: 1, title: 'Beta' },
            ],
            true,
            5,
          )
        }
        throw new Error('network error')
      }
      if (cmd === 'reorder_playlist_tracks') {
        reorderCalls.push(args)
        return null
      }
      return null
    })

    const wrapper = mount(PlaylistView, { attachTo: document.body })
    await openPlaylist(wrapper)

    await wrapper.get('button[aria-label="Move Beta up"]').trigger('click')
    await flushPromises()

    expect(reorderCalls).toHaveLength(0)
    wrapper.unmount()
  })
})

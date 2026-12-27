import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import ExplicitBadge from '@/components/ui/ExplicitBadge.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import StatusBar from '@/components/StatusBar.vue'
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import { DENSITY_ROW_HEIGHTS, COMPACT_TRACK_ROW_HEIGHT_PX } from '@/design/system'
import { useGlobalTasks, resetGlobalTasks } from '@/composables/useGlobalTasks'
import { useEventBus } from '@/composables/useEventBus'
import { usePlayer } from '@/composables/usePlayer'
import { mockInvoke, resetMocks } from '../setup'

const mockPush = vi.fn()
vi.mock('vue-router', () => ({
  useRouter: () => ({ push: mockPush, replace: vi.fn(), currentRoute: { value: { path: '/' } } }),
  useRoute: () => ({ query: {}, params: {}, path: '/' }),
}))

describe('QA WP-9 & X-31 shared components', () => {
  beforeEach(() => {
    resetMocks()
    resetGlobalTasks()
    useEventBus().offAll()
    mockPush.mockReset()
    document.body.innerHTML = ''
    const player = usePlayer()
    player.queue.value = []
    player.current.value = null
    player.closeFullscreen()
  })

  afterEach(() => {
    resetGlobalTasks()
    useEventBus().offAll()
    document.body.innerHTML = ''
  })

  it('ExplicitBadge renders accessible label only when explicit is truthy and forwards testid', () => {
    expect(mount(ExplicitBadge, { props: { explicit: false } }).find('[data-testid="explicit-badge"]').exists()).toBe(false)
    expect(mount(ExplicitBadge, { props: { explicit: null } }).find('[data-testid="explicit-badge"]').exists()).toBe(false)

    const visible = mount(ExplicitBadge, { props: { explicit: true }, attrs: { 'data-testid': 'custom-exp' } })
    const el = visible.get('[data-testid="custom-exp"]')
    expect(el.attributes('aria-label')).toBe('Explicit')
    expect(el.attributes('role')).toBe('img')
    expect(el.text()).toBe('E')
  })

  it('ContextMenu stops Escape propagation, closes on outside scroll, and keeps root unclipped', async () => {
    const wrapper = mount(ContextMenu, {
      props: {
        open: true,
        x: 100,
        y: 100,
        items: [{ id: 'play-now', label: 'Play now', icon: 'play_arrow', run: () => {} }],
      },
      attachTo: document.body,
    })
    await flushPromises()
    await nextTick()

    const root = document.body.querySelector('[data-testid="context-menu"]') as HTMLElement
    expect(root.className).not.toContain('overflow-hidden')

    const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
    root.dispatchEvent(esc)
    expect(esc.defaultPrevented).toBe(true)
    expect(wrapper.emitted('close')).toHaveLength(1)

    // Scroll inside root should NOT close; scroll outside should close.
    root.dispatchEvent(new Event('scroll', { bubbles: true }))
    expect(wrapper.emitted('close')).toHaveLength(1)
    document.body.dispatchEvent(new Event('scroll', { bubbles: true }))
    expect(wrapper.emitted('close')).toHaveLength(2)
    wrapper.unmount()
  })

  it('DENSITY_ROW_HEIGHTS aligns every track-row type to 38px in compact mode (C-64, X-74)', () => {
    expect(COMPACT_TRACK_ROW_HEIGHT_PX).toBe(38)
    for (const key of [
      'track',
      'trackGroup',
      'artistTrack',
      'playlistTrack',
      'lyricsTrack',
      'metadataTrack',
      'download',
      'queueTrack',
    ] as const) {
      expect(DENSITY_ROW_HEIGHTS[key].compact, key).toBe(38)
    }
  })

  it('StatusBar Retry Sync invokes real syncService via retryTask instead of navigating (X-31)', async () => {
    const calls: string[] = []
    mockInvoke((cmd) => {
      calls.push(cmd)
      if (cmd === 'sync_service') return { success: true, errors: [] }
      return null
    })

    const { addTask } = useGlobalTasks()
    addTask({
      id: 'sync-qobuz',
      type: 'sync',
      name: 'Syncing Qobuz',
      status: 'failed',
      progress: 40,
      service: 'Qobuz',
      error: 'Timeout',
    })

    const wrapper = mount(StatusBar, { attachTo: document.body })
    await flushPromises()
    await wrapper.get('.sync-status').trigger('click')
    await flushPromises()

    await wrapper.get('[data-testid="status-bar-retry-sync"]').trigger('click')
    await flushPromises()

    expect(calls).toContain('sync_service')
    expect(mockPush).not.toHaveBeenCalledWith('/downloads')
    wrapper.unmount()
  })

  it('StatusBar Dismiss clears failed tasks and routes requires_auth to Accounts (X-31)', async () => {
    const { addTask, allTasks } = useGlobalTasks()
    addTask({
      id: 'metadata-musicbrainz',
      type: 'metadata',
      name: 'MusicBrainz',
      status: 'failed',
      progress: 0,
      error: 'Rate limited',
    })

    const wrapper = mount(StatusBar, { attachTo: document.body })
    await flushPromises()
    await wrapper.get('.sync-status').trigger('click')
    await flushPromises()

    expect(wrapper.find('.status-popover').text()).toContain('Rate limited')
    await wrapper.get('[data-testid="status-bar-dismiss-failed"]').trigger('click')
    await flushPromises()
    expect(allTasks.value).toHaveLength(0)

    addTask({
      id: 'sync-tidal',
      type: 'sync',
      name: 'Syncing Tidal',
      status: 'requires_auth',
      progress: 0,
      service: 'Tidal',
      error: 'Session expired',
      requiresAuth: true,
    })
    await flushPromises()
    await wrapper.get('.sync-status').trigger('click')
    await flushPromises()
    await wrapper.get('[data-testid="status-bar-reconnect"]').trigger('click')
    await flushPromises()
    expect(mockPush).toHaveBeenCalledWith('/accounts')
    wrapper.unmount()
  })

  it('StatusBar mini player opens the central context menu on right-click (C-38, X-23)', async () => {
    const player = usePlayer()
    player.current.value = { id: 9, title: 'Mini Track', artist: 'Artist', album: 'Album', coverUrl: null }

    const wrapper = mount(StatusBar, { attachTo: document.body })
    await flushPromises()
    await wrapper.get('[data-testid="status-bar-player"]').trigger('contextmenu', { clientX: 50, clientY: 50 })
    await flushPromises()
    await nextTick()

    const menu = document.body.querySelector('[data-testid="status-player-context-menu"]')
    expect(menu).not.toBeNull()
    expect(menu?.textContent).toContain('Open full player')
    wrapper.unmount()
  })

  it('FullscreenPlayer queue rows show album, quality, duration, explicit badge, SelectionBar, and Ctrl+A (C-67, C-58, X-63)', async () => {
    const player = usePlayer()
    player.queue.value = [
      {
        entryId: 'e1',
        trackId: 10,
        track: {
          id: 10,
          title: 'First Cut',
          artist: 'Band',
          album: 'Debut LP',
          durationMs: 215000,
          quality: 'FLAC 24/96',
          explicit: true,
        },
      },
      {
        entryId: 'e2',
        trackId: 11,
        track: {
          id: 11,
          title: 'Second Cut',
          artist: 'Band',
          album: 'Debut LP',
          durationMs: 180000,
          quality: 'FLAC 16/44.1',
          explicit: false,
        },
      },
    ]
    player.isFullscreenOpen.value = true

    const wrapper = mount(FullscreenPlayer, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    ;(document.querySelector('[data-testid="tab-queue"]') as HTMLElement).click()
    await flushPromises()
    await nextTick()

    const firstRow = document.querySelector('[data-testid="queue-row"][data-absolute-index="0"]') as HTMLElement
    expect(firstRow.querySelector('[data-testid="queue-row-album"]')?.textContent).toContain('Debut LP')
    expect(firstRow.querySelector('[data-testid="queue-row-quality"]')?.textContent).toContain('FLAC 24/96')
    expect(firstRow.querySelector('[data-testid="queue-row-duration"]')?.textContent).toBe('3:35')
    expect(firstRow.querySelector('[data-testid="explicit-badge"]')).not.toBeNull()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', ctrlKey: true, bubbles: true, cancelable: true }))
    await flushPromises()
    await nextTick()
    expect(document.querySelector('[data-testid="queue-selection-bar"]')?.textContent).toContain('2 selected')
    wrapper.unmount()
  })
})

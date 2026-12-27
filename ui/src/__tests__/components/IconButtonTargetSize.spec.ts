/**
 * WCAG 2.2 SC 2.5.8 Target Size (Minimum) — Level AA.
 *
 * Verifies the shared `.icon-btn-target` utility class in `main.css` (24x24 CSS px
 * minimum per Technique C42) and its application across StatusBar, DraggableItem,
 * DownloadsView, FullscreenPlayer, PlaylistView, and OnboardingWizard.
 */
import { readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import StatusBar from '@/components/StatusBar.vue'
import DraggableItem from '@/components/settings/DraggableItem.vue'
import DownloadsView from '@/views/DownloadsView.vue'
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import { usePlayer } from '@/composables/usePlayer'
import { resetGlobalTasks } from '@/composables/useGlobalTasks'
import { useEventBus } from '@/composables/useEventBus'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
  useRoute: () => ({ path: '/downloads', query: {}, params: {} }),
}))

const SRC = resolve(__dirname, '../..')

function extractCssRule(css: string, selector: string): string | null {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const match = css.match(new RegExp(`${escaped}\\s*\\{([^}]*)\\}`))
  return match ? match[1] : null
}

function parsePx(ruleBody: string, prop: string): number | null {
  const match = ruleBody.match(new RegExp(`${prop}\\s*:\\s*(\\d+(?:\\.\\d+)?)px`))
  return match ? Number(match[1]) : null
}

describe('WCAG 2.2 SC 2.5.8: shared .icon-btn-target CSS utility', () => {
  it('defines .icon-btn-target in main.css with at least 24x24 CSS px minimum size', () => {
    const mainCss = readFileSync(join(SRC, 'styles/main.css'), 'utf8')
    const rule = extractCssRule(mainCss, '.icon-btn-target')
    expect(rule, '.icon-btn-target rule must exist in ui/src/styles/main.css').not.toBeNull()
    expect(parsePx(rule!, 'min-width')).toBeGreaterThanOrEqual(24)
    expect(parsePx(rule!, 'min-height')).toBeGreaterThanOrEqual(24)
  })
})

describe('WCAG 2.2 SC 2.5.8: StatusBar icon buttons and popover close buttons', () => {
  const player = usePlayer()

  beforeEach(() => {
    resetMocks()
    resetGlobalTasks()
    useEventBus().offAll()
    player.stop()
    player.closeFullscreen()
    mockInvoke((cmd: string) => {
      if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
      if (cmd === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (cmd === 'get_storage_stats') return { used_bytes: 0, total_bytes: 0, free_bytes: 0, breakdown: [] }
      if (cmd === 'get_service_statuses') return []
      return null
    })
  })

  afterEach(() => {
    player.stop()
    player.closeFullscreen()
    resetGlobalTasks()
    useEventBus().offAll()
  })

  it('applies .icon-btn-target to transport, volume, and fullscreen expand buttons', async () => {
    player.current.value = {
      id: 1,
      title: 'Test Track',
      artist: 'Test Artist',
      album: 'Test Album',
    }
    const wrapper = mount(StatusBar)
    await flushPromises()
    await nextTick()

    for (const testid of [
      'status-bar-prev',
      'status-bar-toggle',
      'status-bar-next',
      'status-bar-volume',
      'status-bar-expand-btn',
    ]) {
      const btn = wrapper.find(`[data-testid="${testid}"]`)
      expect(btn.exists(), `missing ${testid}`).toBe(true)
      expect(btn.element.classList.contains('icon-btn-target'), `${testid} missing .icon-btn-target`).toBe(true)
    }

    wrapper.unmount()
  })

  it('applies .icon-btn-target to Sync, Network, and Storage popover close buttons', async () => {
    const wrapper = mount(StatusBar)
    await flushPromises()

    // Background Processes popover
    await wrapper.find('.sync-status').trigger('click')
    await nextTick()
    const syncClose = wrapper.find('.status-popover button')
    expect(syncClose.exists()).toBe(true)
    expect(syncClose.element.classList.contains('icon-btn-target')).toBe(true)
    await syncClose.trigger('click')
    await nextTick()

    // Network Status popover
    await wrapper.find('[data-testid="status-bar-network"]').trigger('click')
    await nextTick()
    const networkClose = wrapper.find('.status-popover button')
    expect(networkClose.exists()).toBe(true)
    expect(networkClose.element.classList.contains('icon-btn-target')).toBe(true)
    await networkClose.trigger('click')
    await nextTick()

    // Storage Details popover
    await wrapper.find('[data-testid="status-bar-storage"]').trigger('click')
    await nextTick()
    const storageClose = wrapper.find('.status-popover button')
    expect(storageClose.exists()).toBe(true)
    expect(storageClose.element.classList.contains('icon-btn-target')).toBe(true)

    wrapper.unmount()
  })
})

describe('WCAG 2.2 SC 2.5.8: DraggableItem reorder buttons', () => {
  it('applies .icon-btn-target to move-up and move-down buttons', () => {
    const wrapper = mount(DraggableItem, {
      props: { text: 'Qobuz', index: 2, total: 3 },
    })

    const up = wrapper.find('button[aria-label="Move Qobuz up"]')
    const down = wrapper.find('button[aria-label="Move Qobuz down"]')
    expect(up.exists()).toBe(true)
    expect(down.exists()).toBe(true)
    expect(up.element.classList.contains('icon-btn-target')).toBe(true)
    expect(down.element.classList.contains('icon-btn-target')).toBe(true)

    wrapper.unmount()
  })
})

describe('WCAG 2.2 SC 2.5.8: DownloadsView row action buttons', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((cmd: string) => {
      if (cmd === 'get_queue') {
        return [
          {
            id: 42,
            track_id: 7,
            target_title: 'Completed Song',
            target_artist: 'Artist Name',
            service_name: 'qobuz',
            status: 'complete',
            progress_percent: 100,
            error_message: null,
            created_at: '2026-08-17T04:00:00Z',
          },
        ]
      }
      if (cmd === 'get_queue_stats') {
        return { total: 1, queued: 0, downloading: 0, completed: 1, failed: 0 }
      }
      if (cmd === 'get_worker_status') {
        return { running: true, paused: false, active_downloads: 0, max_concurrent: 3, is_running: true, is_paused: false }
      }
      if (cmd === 'get_download_jobs') return []
      return undefined
    })
  })

  it('applies .icon-btn-target to Show details, Show in folder, and Remove from queue buttons', async () => {
    const wrapper = mount(DownloadsView)
    await flushPromises()
    await nextTick()

    const detailsBtn = wrapper.find('button[aria-label="Show details"]')
    const folderBtn = wrapper.find('button[aria-label="Show in folder"]')
    const removeBtn = wrapper.find('button[data-testid="row-remove"]')

    expect(detailsBtn.exists()).toBe(true)
    expect(folderBtn.exists()).toBe(true)
    expect(removeBtn.exists()).toBe(true)
    expect(detailsBtn.element.classList.contains('icon-btn-target')).toBe(true)
    expect(folderBtn.element.classList.contains('icon-btn-target')).toBe(true)
    expect(removeBtn.element.classList.contains('icon-btn-target')).toBe(true)

    wrapper.unmount()
  })
})

describe('WCAG 2.2 SC 2.5.8: FullscreenPlayer cover switcher pills and icon buttons', () => {
  const player = usePlayer()

  beforeEach(() => {
    resetMocks()
    player.stop()
    player.closeFullscreen()
    mockInvoke((cmd: string) => {
      if (cmd === 'get_track_metadata') {
        return {
          track_id: 99,
          title: 'Animated Track',
          artist_name: 'Artist',
          album_name: 'Album',
          album_id: 10,
          animated_cover_path: '/music/Artist/Album/animated_cover.webp',
          cover_art_url: 'https://example.com/cover.jpg',
          sources: [],
        }
      }
      if (cmd === 'get_lyrics') return null
      return null
    })
  })

  afterEach(() => {
    player.stop()
    player.closeFullscreen()
  })

  it('gives cover switcher pills and dock icon buttons >= 24px target sizing', async () => {
    player.current.value = {
      id: 99,
      title: 'Animated Track',
      artist: 'Artist',
      album: 'Album',
      coverUrl: 'https://example.com/cover.jpg',
    }
    player.openFullscreen()
    const wrapper = mount(FullscreenPlayer, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    const animatedPill = document.querySelector<HTMLButtonElement>('[data-testid="toggle-cover-animated"]')
    const hdPill = document.querySelector<HTMLButtonElement>('[data-testid="toggle-cover-hd"]')
    expect(animatedPill).not.toBeNull()
    expect(hdPill).not.toBeNull()
    expect(animatedPill!.classList.contains('filter-pill')).toBe(true)
    expect(hdPill!.classList.contains('filter-pill')).toBe(true)

    for (const testid of [
      'fullscreen-shuffle',
      'fullscreen-repeat',
      'fullscreen-prev',
      'fullscreen-next',
      'fullscreen-mute',
    ]) {
      const btn = document.querySelector<HTMLButtonElement>(`[data-testid="${testid}"]`)
      expect(btn, `missing ${testid}`).not.toBeNull()
      expect(btn!.classList.contains('target-min')).toBe(true)
    }

    wrapper.unmount()
  })
})

describe('WCAG 2.2 SC 2.5.8: compact checkbox label hit-area containers', () => {
  it('wraps compact checkboxes in PlaylistView.vue inside >= 24px label containers', () => {
    const playlistSrc = readFileSync(join(SRC, 'views/PlaylistView.vue'), 'utf8')
    // Both push toggle labels wrapping h-4 w-4 checkboxes must enforce at least 24px height (min-h-6).
    const pushToggleLabel = playlistSrc.match(/<label[^>]*v-if="selectedPushState\.is_remote[^>]*>/)
    const sourceToggleLabel = playlistSrc.match(/<label[^>]*v-if="source\.linked[^>]*>/)
    expect(pushToggleLabel, 'playlist push toggle label not found').not.toBeNull()
    expect(sourceToggleLabel, 'playlist source push toggle label not found').not.toBeNull()
    expect(pushToggleLabel![0]).toMatch(/\bmin-h-(6|8|\[24px\])\b/)
    expect(sourceToggleLabel![0]).toMatch(/\bmin-h-(6|8|\[24px\])\b/)
  })

  it('wraps compact checkbox in OnboardingWizard.vue inside a >= 24px label container when present', async () => {
    const onboardingSrc = readFileSync(join(SRC, 'components/OnboardingWizard.vue'), 'utf8')
    const tourLabel = onboardingSrc.match(/<label[^>]*>\s*<input[^>]*v-model="takeTour"/)
    if (!tourLabel) {
      // #1076 replaced the modal OnboardingWizard takeTour step with Dashboard setup.
      expect(onboardingSrc).not.toContain('v-model="takeTour"')
      return
    }
    expect(tourLabel[0]).toMatch(/\bmin-h-(6|8|\[24px\])\b/)
  })
})

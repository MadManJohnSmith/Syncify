import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import { createMemoryHistory, createRouter } from 'vue-router'
import App from '@/App.vue'
import StatusBar from '@/components/StatusBar.vue'
import AudioOutputDeviceSwitcher from '@/components/player/AudioOutputDeviceSwitcher.vue'
import LibraryView from '@/views/LibraryView.vue'
import LyricsView from '@/views/LyricsView.vue'
import MigrationView from '@/views/MigrationView.vue'
import { resetGlobalTasks } from '@/composables/useGlobalTasks'
import { useEventBus } from '@/composables/useEventBus'
import { usePlayer } from '@/composables/usePlayer'
import { resetDensityForTests } from '@/composables/useDensity'
import { mockInvoke, resetMocks } from '../setup'

const Blank = { template: '<div />' }

function makeRouter(initialPath = '/dashboard') {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', redirect: '/dashboard' },
      { path: '/dashboard', component: Blank },
      { path: '/library', component: Blank },
      { path: '/playlists', component: Blank },
      { path: '/lyrics', component: Blank },
      { path: '/migrate', component: Blank },
      { path: '/:pathMatch(.*)*', component: Blank },
    ],
  })
  void router.push(initialPath)
  return router
}

afterEach(() => {
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  resetGlobalTasks()
  useEventBus().offAll()
  usePlayer().stop()
})

describe('App.vue narrow-viewport mobile navigation drawer focus management', () => {
  beforeEach(() => {
    resetMocks()
    resetDensityForTests()
  })

  it('moves focus into drawer, traps Tab, marks #app inert, and restores trigger focus on Escape and backdrop close', async () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true }))
    const appRoot = document.createElement('div')
    appRoot.id = 'app'
    document.body.appendChild(appRoot)

    const router = makeRouter('/dashboard')
    await router.isReady()

    const wrapper = mount(App, {
      attachTo: appRoot,
      global: {
        plugins: [router],
        stubs: {
          SplashScreen: true,
          StatusBar: true,
          ToastNotifications: true,
          CommandPalette: true,
          KeyboardShortcuts: true,
          SearchView: true,
        },
      },
    })
    await flushPromises()

    const toggleBtn = wrapper.get('[data-testid="nav-drawer-toggle"]')
    ;(toggleBtn.element as HTMLElement).focus()
    expect(document.activeElement).toBe(toggleBtn.element)

    await toggleBtn.trigger('click')
    await flushPromises()
    await nextTick()

    const dialog = document.querySelector('[role="dialog"]') as HTMLElement
    expect(dialog).not.toBeNull()
    expect(dialog.classList.contains('is-placement-left')).toBe(true)
    expect(appRoot.hasAttribute('inert')).toBe(true)
    expect(dialog.contains(document.activeElement)).toBe(true)

    // Shift+Tab from first focusable wraps inside the dialog
    const links = Array.from(dialog.querySelectorAll<HTMLElement>('a[href], button:not([disabled])'))
    expect(links.length).toBeGreaterThan(1)
    links[0].focus()
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, cancelable: true, bubbles: true }))
    expect(document.activeElement).toBe(links[links.length - 1])

    // Escape closes and restores focus to trigger
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true }))
    await flushPromises()
    await nextTick()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(appRoot.hasAttribute('inert')).toBe(false)
    expect(document.activeElement).toBe(toggleBtn.element)

    // Re-open and close via backdrop click -> restores focus to trigger
    await toggleBtn.trigger('click')
    await flushPromises()
    await nextTick()
    const backdrop = document.querySelector('[data-testid="nav-backdrop"]') as HTMLElement
    expect(backdrop).not.toBeNull()
    backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await flushPromises()
    await nextTick()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(document.activeElement).toBe(toggleBtn.element)

    wrapper.unmount()
  })
})

describe('StatusBar.vue PopoverPanel dialogs and focus return', () => {
  beforeEach(() => {
    resetMocks()
    resetGlobalTasks()
    useEventBus().offAll()
    usePlayer().stop()
  })

  it.each([
    {
      name: 'Background Processes',
      triggerSelector: '.sync-status',
      closeLabel: 'Close background processes',
      dialogName: 'Background Processes',
    },
    {
      name: 'Network Status',
      triggerSelector: '[data-testid="status-bar-network"]',
      closeLabel: 'Close network status',
      dialogName: 'Network Status',
    },
    {
      name: 'Storage Details',
      triggerSelector: '[data-testid="status-bar-storage"]',
      closeLabel: 'Close storage details',
      dialogName: 'Storage Details',
    },
  ])('$name exposes dialog role, aria-controls, moves focus in, and restores trigger focus on Escape and close button', async ({ triggerSelector, closeLabel, dialogName }) => {
    const router = makeRouter('/dashboard')
    await router.isReady()

    const wrapper = mount(StatusBar, {
      attachTo: document.body,
      global: { plugins: [router] },
    })
    await flushPromises()

    const trigger = wrapper.get(triggerSelector)
    expect(trigger.attributes('aria-haspopup')).toBe('dialog')
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(trigger.attributes('aria-controls')).toBeUndefined()

    ;(trigger.element as HTMLElement).focus()
    await trigger.trigger('click')
    await flushPromises()
    await nextTick()

    expect(trigger.attributes('aria-expanded')).toBe('true')
    const controlsId = trigger.attributes('aria-controls')
    expect(controlsId).toBeTruthy()

    const dialog = wrapper.get(`#${controlsId}`)
    expect(dialog.attributes('role')).toBe('dialog')
    expect(dialog.attributes('aria-label')).toBe(dialogName)
    expect(dialog.element.contains(document.activeElement)).toBe(true)

    // Escape closes and returns focus to trigger
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true }))
    await flushPromises()
    await nextTick()
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(trigger.element)

    // Re-open and close via close button -> returns focus to trigger
    await trigger.trigger('click')
    await flushPromises()
    await nextTick()
    const closeBtn = wrapper.get(`button[aria-label="${closeLabel}"]`)
    await closeBtn.trigger('click')
    await flushPromises()
    await nextTick()
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(trigger.element)

    wrapper.unmount()
  })
})

describe('AudioOutputDeviceSwitcher.vue useMenuButton keyboard navigation & ARIA', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((command) => {
      if (command === 'player_list_output_devices') {
        return {
          devices: [
            { id: 'dev-1', name: 'Speakers', is_default: true },
            { id: 'dev-2', name: 'Headphones', is_default: false },
          ],
          selected_device_id: null,
          selected_device_name: null,
          active_device_id: 'dev-1',
          active_device_name: 'Speakers',
          using_default: true,
          fallback_reason: null,
        }
      }
      return null
    })
  })

  it('opens with ArrowDown/ArrowUp/click, cycles with Arrow/Home/End, keeps Refresh outside role="menu", and restores focus on Escape', async () => {
    const wrapper = mount(AudioOutputDeviceSwitcher, {
      attachTo: document.body,
    })
    await flushPromises()

    const trigger = wrapper.get('[data-testid="output-device-trigger"]')
    expect(trigger.attributes('aria-haspopup')).toBe('menu')
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(trigger.attributes('aria-controls')).toBeUndefined()

    // Open with ArrowDown -> focuses first enabled menuitemradio
    ;(trigger.element as HTMLElement).focus()
    await trigger.trigger('keydown', { key: 'ArrowDown' })
    await flushPromises()
    await nextTick()

    expect(trigger.attributes('aria-expanded')).toBe('true')
    const menuId = trigger.attributes('aria-controls')
    expect(menuId).toBeTruthy()

    const menu = wrapper.get(`#${menuId}`)
    expect(menu.attributes('role')).toBe('menu')

    // Refresh button must NOT be inside role="menu"
    const refreshBtn = wrapper.get('[data-testid="output-device-refresh"]')
    expect(menu.element.contains(refreshBtn.element)).toBe(false)

    // Every button inside role="menu" must be a menuitemradio
    const buttonsInMenu = menu.findAll('button')
    expect(buttonsInMenu.length).toBeGreaterThanOrEqual(3)
    for (const btn of buttonsInMenu) {
      expect(btn.attributes('role')).toBe('menuitemradio')
    }

    expect(document.activeElement).toBe(buttonsInMenu[0].element)

    // ArrowDown -> second item
    await menu.trigger('keydown', { key: 'ArrowDown' })
    expect(document.activeElement).toBe(buttonsInMenu[1].element)

    // End -> last item
    await menu.trigger('keydown', { key: 'End' })
    expect(document.activeElement).toBe(buttonsInMenu[buttonsInMenu.length - 1].element)

    // Home -> first item
    await menu.trigger('keydown', { key: 'Home' })
    expect(document.activeElement).toBe(buttonsInMenu[0].element)

    // Escape -> closes and restores focus to trigger
    await menu.trigger('keydown', { key: 'Escape' })
    await nextTick()
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(trigger.element)

    // ArrowUp on trigger -> opens and focuses last enabled item
    await trigger.trigger('keydown', { key: 'ArrowUp' })
    await flushPromises()
    await nextTick()
    const reopenedItems = wrapper.get('[role="menu"]').findAll('[role="menuitemradio"]:not([disabled])')
    expect(document.activeElement).toBe(reopenedItems[reopenedItems.length - 1].element)

    wrapper.unmount()
  })
})

describe('LibraryView.vue track-playlists popover focus management', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('opens track-playlists-popover as dialog, moves focus in, and returns focus to badge on Escape and close button', async () => {
    mockInvoke((command) => {
      if (command === 'query_library') {
        return {
          tracks: [
            {
              id: 42,
              title: 'Midnight City',
              artist_name: 'M83',
              artist_id: null,
              album_name: 'Hurry Up',
              album_id: null,
              duration_ms: 243000,
              isrc: 'TEST42',
              services: 'Spotify',
              quality: '320kbps',
              download_status: 'downloaded',
              metadata_score: 90,
              lyrics_type: 'none',
              cover_art_url: null,
              track_number: 1,
              disc_number: 1,
              genre: null,
              bpm: null,
              musical_key: null,
              release_year: null,
              explicit: null,
              file_path: null,
              musicbrainz_id: null,
              playlist_count: 2,
              quarantined: false,
            },
          ],
          total: 1,
          offset: 0,
          limit: 100,
          has_more: false,
          counts: {
            total: 1,
            favorites: 0,
            downloaded: 1,
            inPlaylists: 1,
            albums: 1,
            artists: 1,
            duplicates: 0,
            quarantine: 0,
            byService: [],
            byAccount: [],
          },
        }
      }
      if (command === 'get_library_track_detail') {
        return {
          track: { id: 42, title: 'Midnight City', artist: 'M83', album: 'Hurry Up' },
          sources: [],
          memberships: [
            {
              accountId: 1,
              displayName: 'Alice',
              serviceName: 'spotify',
              collection: 'playlist',
              collectionId: 7,
              collectionName: 'Synthwave',
              quarantined: false,
            },
          ],
          download: null,
          quarantine: null,
          duplicateGroup: null,
        }
      }
      if (command === 'get_playlists') return []
      return null
    })

    const router = makeRouter('/library')
    await router.isReady()

    const wrapper = mount(LibraryView, {
      attachTo: document.body,
      global: { plugins: [router] },
    })
    await flushPromises()
    await nextTick()

    const badge = wrapper.get('[data-testid="track-in-playlist-badge"]')
    expect(badge.attributes('aria-haspopup')).toBe('dialog')
    ;(badge.element as HTMLElement).focus()
    await badge.trigger('click')
    await flushPromises()
    await nextTick()

    const popover = wrapper.get('[data-testid="track-playlists-popover"]')
    expect(popover.attributes('role')).toBe('dialog')
    expect(popover.attributes('aria-label')).toContain('Midnight City')
    expect(popover.element.contains(document.activeElement)).toBe(true)

    // Escape closes and returns focus to badge
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true }))
    await nextTick()
    expect(wrapper.find('[data-testid="track-playlists-popover"]').exists()).toBe(false)
    expect(document.activeElement).toBe(badge.element)

    // Re-open and close via close button -> returns focus to badge
    await badge.trigger('click')
    await flushPromises()
    await nextTick()
    await wrapper.get('button[aria-label="Close track playlists"]').trigger('click')
    await nextTick()
    expect(wrapper.find('[data-testid="track-playlists-popover"]').exists()).toBe(false)
    expect(document.activeElement).toBe(badge.element)

    wrapper.unmount()
  })
})

describe('LyricsView.vue Fetch and Export menus useMenuButton keyboard navigation', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('exposes menu ARIA attributes, cycles items with Arrow/Home/End, and restores focus on Escape', async () => {
    mockInvoke((command) => {
      if (command === 'get_library') {
        return [
          {
            id: 1,
            title: 'Track One',
            artist: 'Artist One',
            album: 'Album One',
            duration: 200,
            has_lyrics: true,
            lyrics_synced: true,
          },
        ]
      }
      if (command === 'get_lyrics_stats') {
        return { total: 1, synced: 1, unsynced: 0, missing: 0 }
      }
      return []
    })

    const router = makeRouter('/lyrics')
    await router.isReady()

    const wrapper = mount(LyricsView, {
      attachTo: document.body,
      global: { plugins: [router] },
    })
    await flushPromises()

    // Select a track so the batch SelectionBar appears
    const vm = wrapper.vm as unknown as { selectedTracks: number[] }
    vm.selectedTracks = [1]
    await nextTick()

    for (const prefix of ['lyrics-batch-fetch', 'lyrics-batch-export']) {
      const trigger = wrapper.get(`[data-testid="${prefix}-trigger"]`)
      expect(trigger.attributes('aria-haspopup')).toBe('menu')
      expect(trigger.attributes('aria-expanded')).toBe('false')
      expect(trigger.attributes('aria-controls')).toBeUndefined()

      ;(trigger.element as HTMLElement).focus()
      await trigger.trigger('keydown', { key: 'ArrowDown' })
      await nextTick()

      expect(trigger.attributes('aria-expanded')).toBe('true')
      const menuId = trigger.attributes('aria-controls')
      expect(menuId).toBeTruthy()
      const menu = wrapper.get(`#${menuId}`)
      expect(menu.attributes('role')).toBe('menu')

      const items = menu.findAll('[role="menuitem"]')
      expect(items.length).toBe(3)
      expect(document.activeElement).toBe(items[0].element)

      await menu.trigger('keydown', { key: 'ArrowDown' })
      expect(document.activeElement).toBe(items[1].element)

      await menu.trigger('keydown', { key: 'End' })
      expect(document.activeElement).toBe(items[2].element)

      await menu.trigger('keydown', { key: 'Home' })
      expect(document.activeElement).toBe(items[0].element)

      await menu.trigger('keydown', { key: 'Escape' })
      await nextTick()
      expect(trigger.attributes('aria-expanded')).toBe('false')
      expect(document.activeElement).toBe(trigger.element)
    }

    wrapper.unmount()
  })
})

describe('MigrationView.vue Recent migrations menu and 4-step wizard focus handoff', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((command) => {
      if (command === 'get_service_statuses') {
        return [
          { name: 'spotify', connected: true, account_id: 1, display_name: 'Alice' },
          { name: 'tidal', connected: true, account_id: 2, display_name: 'Bob' },
        ]
      }
      if (command === 'get_accounts') {
        return [
          { id: 1, service: 'spotify', display_name: 'Alice', is_active: true },
          { id: 2, service: 'tidal', display_name: 'Bob', is_active: true },
        ]
      }
      if (command === 'get_migration_history') {
        return [
          {
            id: 101,
            source_service: 'spotify',
            dest_service: 'tidal',
            status: 'completed',
            total_items: 10,
            completed_items: 10,
            failed_items: 0,
            skipped_items: 0,
            created_at: '2026-01-01T00:00:00Z',
          },
        ]
      }
      if (command === 'get_migration_templates') return []
      if (command === 'get_supported_migration_destinations') return ['tidal', 'qobuz']
      if (command === 'preview_migration') {
        return {
          total: 5,
          matched: 5,
          doubtful: 0,
          unmatched: 0,
          items: [],
          destinations: [],
        }
      }
      if (command === 'check_migration_preflight') {
        return { ok: true, blockers: [], warnings: [] }
      }
      return []
    })
  })

  it('operates Recent migrations menu with keyboard and restores focus on Escape', async () => {
    const router = makeRouter('/migrate')
    await router.isReady()

    const wrapper = mount(MigrationView, {
      attachTo: document.body,
      global: { plugins: [router] },
    })
    await flushPromises()

    const trigger = wrapper.get('[data-testid="recent-migrations-trigger"]')
    expect(trigger.attributes('aria-haspopup')).toBe('menu')
    expect(trigger.attributes('aria-expanded')).toBe('false')

    ;(trigger.element as HTMLElement).focus()
    await trigger.trigger('keydown', { key: 'ArrowDown' })
    await nextTick()

    expect(trigger.attributes('aria-expanded')).toBe('true')
    const menuId = trigger.attributes('aria-controls')
    expect(menuId).toBeTruthy()
    const menu = wrapper.get(`#${menuId}`)
    expect(menu.attributes('role')).toBe('menu')

    const items = menu.findAll('[role="menuitem"]')
    expect(items.length).toBeGreaterThanOrEqual(1)
    expect(document.activeElement).toBe(items[0].element)

    await menu.trigger('keydown', { key: 'Escape' })
    await nextTick()
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(trigger.element)

    wrapper.unmount()
  })

  it('moves focus to each new step heading h2[tabindex="-1"] across all 4 steps on nextStep() and prevStep()', async () => {
    const router = makeRouter('/migrate')
    await router.isReady()

    const wrapper = mount(MigrationView, {
      attachTo: document.body,
      global: {
        plugins: [router],
      },
    })
    await flushPromises()

    const vm = wrapper.vm as unknown as {
      currentStep: number
      sourceService: string
      destinationServices: string[]
      selectedContent: string[]
      nextStep: () => void
      prevStep: () => void
      onWizardStepAfterEnter: (el: Element) => void
    }

    // Step 1 -> Step 2
    vm.sourceService = 'spotify'
    await nextTick()
    vm.nextStep()
    await flushPromises()
    await nextTick()
    const step2Heading = wrapper.get('[data-testid="destination-step"] h2[tabindex="-1"]')
    vm.onWizardStepAfterEnter(wrapper.get('[data-testid="destination-step"]').element)
    expect(document.activeElement).toBe(step2Heading.element)

    // Step 2 -> Step 3
    vm.destinationServices = ['tidal']
    vm.selectedContent = ['favorites']
    await nextTick()
    vm.nextStep()
    await flushPromises()
    await nextTick()
    const step3Heading = wrapper.get('[data-testid="preview-step"] h2[tabindex="-1"]')
    vm.onWizardStepAfterEnter(wrapper.get('[data-testid="preview-step"]').element)
    expect(document.activeElement).toBe(step3Heading.element)

    // Step 3 -> Step 4 (verifies semantic h2 on transfer-step)
    vm.nextStep()
    await flushPromises()
    await nextTick()
    const step4Heading = wrapper.get('[data-testid="transfer-step"] h2[tabindex="-1"]')
    vm.onWizardStepAfterEnter(wrapper.get('[data-testid="transfer-step"]').element)
    expect(document.activeElement).toBe(step4Heading.element)

    // Step 4 -> Step 3 via prevStep()
    vm.prevStep()
    await flushPromises()
    await nextTick()
    const backToStep3 = wrapper.get('[data-testid="preview-step"] h2[tabindex="-1"]')
    vm.onWizardStepAfterEnter(wrapper.get('[data-testid="preview-step"]').element)
    expect(document.activeElement).toBe(backToStep3.element)

    // Step 3 -> Step 2 -> Step 1 via prevStep()
    vm.prevStep()
    await flushPromises()
    await nextTick()
    vm.prevStep()
    await flushPromises()
    await nextTick()
    const backToStep1 = wrapper.get('[data-testid="source-step"] h2[tabindex="-1"]')
    vm.onWizardStepAfterEnter(wrapper.get('[data-testid="source-step"]').element)
    expect(document.activeElement).toBe(backToStep1.element)

    wrapper.unmount()
  })
})

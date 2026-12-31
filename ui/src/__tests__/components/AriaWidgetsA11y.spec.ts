import { describe, it, expect, beforeEach, vi } from 'vitest'
import { defineComponent, nextTick, ref } from 'vue'
import { flushPromises, mount } from '@vue/test-utils'
import axe from 'axe-core'
import { mockInvoke, resetMocks } from '../setup'

import CommandPalette from '@/components/CommandPalette.vue'
import SearchView from '@/views/SearchView.vue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import SplitActionButton from '@/components/ui/SplitActionButton.vue'
import UserReportsModal from '@/components/UserReportsModal.vue'
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import AccountsView from '@/views/AccountsView.vue'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import SegmentedTabs, { segmentedPanelId, segmentedTabId } from '@/components/ui/SegmentedTabs.vue'
import ArtistDetailView from '@/views/ArtistDetailView.vue'
import MigrationView from '@/views/MigrationView.vue'
import SettingsView from '@/views/SettingsView.vue'
import { usePlayer } from '@/composables/usePlayer'

const mockPush = vi.fn()
const mockReplace = vi.fn()
const mockBack = vi.fn()

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: mockPush, replace: mockReplace, back: mockBack }),
  useRoute: () => ({ params: { id: '1' }, query: {} }),
}))

const ARIA_AXE_OPTIONS: axe.RunOptions = {
  runOnly: {
    type: 'rule',
    values: [
      'aria-allowed-attr',
      'aria-allowed-role',
      'aria-command-name',
      'aria-dialog-name',
      'aria-hidden-focus',
      'aria-input-field-name',
      'aria-required-attr',
      'aria-required-children',
      'aria-required-parent',
      'aria-roles',
      'aria-valid-attr',
      'aria-valid-attr-value',
      'nested-interactive',
    ],
  },
}

async function expectNoAriaViolations(container: Element) {
  const results = await axe.run(container, ARIA_AXE_OPTIONS)
  const summary = results.violations.map(
    (v) => `${v.id}: ${v.nodes.map((n) => `${n.html} -> ${n.failureSummary}`).join('; ')}`,
  )
  expect(summary).toEqual([])
}

function expectValidTablistLinks(root: Element) {
  const tablists = Array.from(root.querySelectorAll('[role="tablist"]'))
  expect(tablists.length).toBeGreaterThan(0)
  for (const list of tablists) {
    const tabs = Array.from(list.querySelectorAll('[role="tab"]'))
    expect(tabs.length).toBeGreaterThan(0)
    const tabbable = tabs.filter((t) => t.getAttribute('tabindex') === '0')
    expect(tabbable.length).toBe(1)

    const selected = tabs.find((t) => t.getAttribute('aria-selected') === 'true')
    expect(selected).toBeTruthy()
    const panelId = selected!.getAttribute('aria-controls')
    expect(panelId).toBeTruthy()
    const panel = root.querySelector(`#${panelId}`) ?? document.getElementById(panelId!)
    expect(panel).toBeTruthy()
    expect(panel!.getAttribute('role')).toBe('tabpanel')
    expect(panel!.getAttribute('aria-labelledby')).toBe(selected!.getAttribute('id'))
  }
}

describe('Shared ARIA widget composables — component & axe-core verification', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    mockReplace.mockReset()
    mockBack.mockReset()
    document.body.innerHTML = ''
  })

  it('CommandPalette exposes combobox/listbox/option semantics and passes axe-core', async () => {
    vi.useFakeTimers()
    try {
      mockInvoke((cmd) => {
        if (cmd === 'search_tracks') {
          return {
            tracks: [
              { id: 1, title: 'Sync Track One', artist_name: 'Artist A', album_name: 'Album A', duration_ms: 180000 },
              { id: 2, title: 'Sync Track Two', artist_name: 'Artist B', album_name: 'Album B', duration_ms: 210000 },
            ],
            total: 2,
          }
        }
        return undefined
      })

      const wrapper = mount(CommandPalette, {
        props: { modelValue: true },
        attachTo: document.body,
      })
      await flushPromises()

      const input = document.body.querySelector<HTMLInputElement>('input[role="combobox"]')!
      expect(input).toBeTruthy()
      expect(input.getAttribute('aria-autocomplete')).toBe('list')

      input.value = 'Sync'
      input.dispatchEvent(new Event('input', { bubbles: true }))
      await vi.advanceTimersByTimeAsync(350)
      await flushPromises()
      await nextTick()

      expect(input.getAttribute('aria-expanded')).toBe('true')
      const listboxId = input.getAttribute('aria-controls')
      expect(listboxId).toBeTruthy()
      expect(document.getElementById(listboxId!)?.getAttribute('role')).toBe('listbox')

      const firstActiveId = input.getAttribute('aria-activedescendant')
      expect(firstActiveId).toBeTruthy()
      const firstOpt = document.getElementById(firstActiveId!)
      expect(firstOpt?.getAttribute('role')).toBe('option')
      expect(firstOpt?.getAttribute('aria-selected')).toBe('true')

      // ArrowDown updates aria-activedescendant and aria-selected
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
      await nextTick()
      const secondActiveId = input.getAttribute('aria-activedescendant')
      expect(secondActiveId).not.toBe(firstActiveId)
      expect(document.getElementById(firstActiveId!)?.getAttribute('aria-selected')).toBe('false')
      expect(document.getElementById(secondActiveId!)?.getAttribute('aria-selected')).toBe('true')

      // ArrowUp moves back
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }))
      await nextTick()
      expect(input.getAttribute('aria-activedescendant')).toBe(firstActiveId)

      // Secondary action button stays reachable outside role="option"
      const secondaryBtn = document.body.querySelector('[data-testid="palette-show-in-library"]')
      expect(secondaryBtn).toBeTruthy()
      expect(secondaryBtn?.closest('[role="option"]')).toBeNull()

      vi.useRealTimers()
      await expectNoAriaViolations(document.body.querySelector('.command-palette')!)
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('SearchView exposes combobox/listbox/option semantics, SegmentedTabs panel links, and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'search_tracks') {
        return {
          tracks: [
            { id: 10, title: 'Alpha', artist_name: 'Art 1', album_name: 'Alb 1', duration_ms: 190000 },
            { id: 11, title: 'Beta', artist_name: 'Art 2', album_name: 'Alb 2', duration_ms: 200000 },
          ],
          total: 2,
        }
      }
      return undefined
    })

    const wrapper = mount(SearchView, {
      props: { initialQuery: 'Alpha', initialTab: 'library' },
      attachTo: document.body,
    })
    await flushPromises()
    await nextTick()

    const modal = document.body.querySelector('[data-testid="search-modal"]')!
    const input = modal.querySelector<HTMLInputElement>('[data-testid="search-modal-input"]')!
    expect(input.getAttribute('role')).toBe('combobox')
    expect(input.getAttribute('aria-expanded')).toBe('true')

    const firstId = input.getAttribute('aria-activedescendant')!
    expect(document.getElementById(firstId)?.getAttribute('role')).toBe('option')
    expect(document.getElementById(firstId)?.getAttribute('aria-selected')).toBe('true')

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
    await nextTick()
    const secondId = input.getAttribute('aria-activedescendant')!
    expect(secondId).not.toBe(firstId)
    expect(document.getElementById(firstId)?.getAttribute('aria-selected')).toBe('false')
    expect(document.getElementById(secondId)?.getAttribute('aria-selected')).toBe('true')

    expectValidTablistLinks(modal)
    await expectNoAriaViolations(modal)
    wrapper.unmount()
  })

  it('QualitySplitButton focuses first enabled item, skips disabled items, restores focus, and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_global_max_quality') return 'lossless'
      return undefined
    })

    const wrapper = mount(QualitySplitButton, {
      props: { testid: 'dl-btn' },
      slots: { default: 'Download' },
      attachTo: document.body,
    })

    const trigger = wrapper.find('[data-testid="dl-btn-quality"]')
    await trigger.trigger('click')
    await flushPromises()
    await nextTick()

    expect(trigger.attributes('aria-expanded')).toBe('true')
    const menuId = trigger.attributes('aria-controls')!
    expect(document.getElementById(menuId)?.getAttribute('role')).toBe('menu')

    const defaultOpt = wrapper.find('[data-testid="quality-option-default"]')
    expect(document.activeElement).toBe(defaultOpt.element)

    await wrapper.find('[role="menu"]').trigger('keydown', { key: 'ArrowDown' })
    expect(document.activeElement).not.toBe(defaultOpt.element)
    expect((document.activeElement as HTMLButtonElement).disabled).toBe(false)

    await expectNoAriaViolations(wrapper.element)

    // Escape closes and restores focus to trigger
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await nextTick()
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger.element)
    wrapper.unmount()
  })

  it('SplitActionButton focuses first enabled item, skips disabled items, restores focus, and passes axe-core', async () => {
    const wrapper = mount(SplitActionButton, {
      props: {
        testid: 'sync-split',
        options: [
          { id: 'disabled-opt', label: 'Disabled', disabled: true },
          { id: 'first-enabled', label: 'First enabled' },
          { id: 'second-enabled', label: 'Second enabled' },
        ],
      },
      slots: { default: 'Sync now' },
      attachTo: document.body,
    })

    const trigger = wrapper.find('[data-testid="sync-split-menu"]')
    await trigger.trigger('click')
    await nextTick()

    const firstEnabled = wrapper.find('[data-testid="sync-split-option-first-enabled"]')
    const secondEnabled = wrapper.find('[data-testid="sync-split-option-second-enabled"]')
    expect(document.activeElement).toBe(firstEnabled.element)

    await wrapper.find('[role="menu"]').trigger('keydown', { key: 'ArrowDown' })
    expect(document.activeElement).toBe(secondEnabled.element)

    await expectNoAriaViolations(wrapper.element)

    await secondEnabled.trigger('click')
    await nextTick()
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger.element)
    expect(wrapper.emitted('choose')).toEqual([['second-enabled']])
    wrapper.unmount()
  })

  it('SplitActionButton binds aria-busy, emits open, flips placement="auto" above 360px, and closes menu on primary click', async () => {
    const wrapper = mount(SplitActionButton, {
      props: {
        testid: 'auto-split',
        busy: true,
        placement: 'auto',
        options: [{ id: 'alt', label: 'Alternative' }],
      },
      slots: { default: 'Run' },
      attachTo: document.body,
    })

    const primary = wrapper.find('[data-testid="auto-split"]')
    const trigger = wrapper.find('[data-testid="auto-split-menu"]')
    expect(primary.attributes('aria-busy')).toBe('true')

    const rectSpy = vi.spyOn(wrapper.element, 'getBoundingClientRect')

    // Below 360px threshold -> opens downward
    rectSpy.mockReturnValue({ top: 120 } as DOMRect)
    await trigger.trigger('click')
    await nextTick()
    expect(wrapper.emitted('open')).toHaveLength(1)
    expect(wrapper.find('[role="menu"]').classes()).toContain('top-full')
    expect(wrapper.find('[role="menu"]').classes()).not.toContain('bottom-full')

    // Primary click closes open menu before emitting primary
    await primary.trigger('click')
    await nextTick()
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)
    expect(wrapper.emitted('primary')).toHaveLength(1)

    // Above 360px threshold -> flips upward
    rectSpy.mockReturnValue({ top: 420 } as DOMRect)
    await trigger.trigger('click')
    await nextTick()
    expect(wrapper.emitted('open')).toHaveLength(2)
    expect(wrapper.find('[role="menu"]').classes()).toContain('bottom-full')
    expect(wrapper.find('[role="menu"]').classes()).not.toContain('top-full')

    // Clearing busy removes aria-busy
    await wrapper.setProps({ busy: false })
    expect(primary.attributes('aria-busy')).toBeUndefined()

    rectSpy.mockRestore()
    wrapper.unmount()
  })

  it('QualitySplitButton defaults trigger testid to quality-menu-toggle when testid is omitted', async () => {
    const wrapper = mount(QualitySplitButton, {
      slots: { default: 'Download' },
      attachTo: document.body,
    })

    const trigger = wrapper.find('[data-testid="quality-menu-toggle"]')
    expect(trigger.exists()).toBe(true)
    wrapper.unmount()
  })

  it('SegmentedTabs exposes idPrefix helpers, roving tabindex, keyboard navigation, and passes axe-core', async () => {
    const Host = defineComponent({
      components: { SegmentedTabs },
      setup() {
        const active = ref('a')
        const items = [
          { value: 'a', label: 'Alpha' },
          { value: 'b', label: 'Beta', disabled: true },
          { value: 'c', label: 'Gamma' },
        ]
        return { active, items, segmentedTabId, segmentedPanelId }
      },
      template: `
        <div>
          <SegmentedTabs v-model="active" :items="items" label="Demo" id-prefix="seg" />
          <div :id="segmentedPanelId('seg', active)" role="tabpanel" :aria-labelledby="segmentedTabId('seg', active)">
            Active: {{ active }}
          </div>
        </div>
      `,
    })

    const wrapper = mount(Host, { attachTo: document.body })
    expectValidTablistLinks(wrapper.element)
    await expectNoAriaViolations(wrapper.element)

    const tabs = wrapper.findAll('[role="tab"]')
    await tabs[0].trigger('keydown', { key: 'ArrowRight' })
    await nextTick()
    expect(tabs[2].attributes('aria-selected')).toBe('true')
    expectValidTablistLinks(wrapper.element)
    wrapper.unmount()
  })

  it('UserReportsModal exposes keyboard tablist + tabpanel links and passes axe-core', async () => {
    const wrapper = mount(UserReportsModal, {
      props: { modelValue: true },
      attachTo: document.body,
    })
    await flushPromises()
    await nextTick()

    const modal = document.body.querySelector('[data-testid="user-reports-modal"]')!
    expectValidTablistLinks(modal)

    const bugTab = modal.querySelector<HTMLElement>('[data-testid="user-reports-tab-bug"]')!
    bugTab.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    await nextTick()
    const feedbackTab = modal.querySelector<HTMLElement>('[data-testid="user-reports-tab-feedback"]')!
    expect(feedbackTab.getAttribute('aria-selected')).toBe('true')
    expectValidTablistLinks(modal)

    await expectNoAriaViolations(modal)
    wrapper.unmount()
  })

  it('FullscreenPlayer exposes keyboard tablist + tabpanel links and passes axe-core', async () => {
    const player = usePlayer()
    player.openFullscreen()

    const wrapper = mount(FullscreenPlayer, {
      attachTo: document.body,
    })
    await flushPromises()
    await nextTick()

    const overlay = document.body.querySelector('[data-testid="fullscreen-player"]')!
    expectValidTablistLinks(overlay)

    const lyricsTab = overlay.querySelector<HTMLElement>('[data-testid="tab-lyrics"]')!
    lyricsTab.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    await nextTick()
    expect(overlay.querySelector('[data-testid="tab-metadata"]')?.getAttribute('aria-selected')).toBe('true')
    expectValidTablistLinks(overlay)

    await expectNoAriaViolations(overlay)
    player.closeFullscreen()
    wrapper.unmount()
  })

  it('AccountsView exposes main and modal keyboard tablists + tabpanel links and passes axe-core', async () => {
    const wrapper = mount(AccountsView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    expectValidTablistLinks(wrapper.element)

    const servicesTab = wrapper.find('[data-testid="accounts-tab-services"]')
    await servicesTab.trigger('keydown', { key: 'End' })
    await nextTick()
    expect(wrapper.find('[data-testid="accounts-tab-activity"]').attributes('aria-selected')).toBe('true')
    expectValidTablistLinks(wrapper.element)

    await expectNoAriaViolations(wrapper.element)
    wrapper.unmount()
  })

  it('IdentityReviewsView exposes keyboard tablist + tabpanel links and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'list_empty_upc_albums') return { items: [], total: 0, decided_count: 0 }
      if (cmd === 'list_library_signals') return { items: [], total: 0 }
      return []
    })

    const wrapper = mount(IdentityReviewsView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    expectValidTablistLinks(wrapper.element)
    const allTab = wrapper.find('[data-testid="reviews-tab-all"]')
    await allTab.trigger('keydown', { key: 'ArrowRight' })
    await nextTick()
    expect(wrapper.find('[data-testid="reviews-tab-identity"]').attributes('aria-selected')).toBe('true')
    expectValidTablistLinks(wrapper.element)

    await expectNoAriaViolations(wrapper.element)
    wrapper.unmount()
  })

  it('ArtistDetailView exposes keyboard tablist + tabpanel links and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_artist') {
        return {
          id: 1,
          name: 'Test Artist',
          album_count: 1,
          track_count: 2,
          albums: [{ id: 10, title: 'Debut', track_count: 2 }],
          top_tracks: [],
          appearances: [],
        }
      }
      if (cmd === 'query_library_artist_tracks') return { tracks: [], total: 0 }
      return undefined
    })

    const wrapper = mount(ArtistDetailView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    expectValidTablistLinks(wrapper.element)
    const tabs = wrapper.findAll('[role="tab"]')
    await tabs[0].trigger('keydown', { key: 'ArrowRight' })
    await nextTick()
    expect(tabs[1].attributes('aria-selected')).toBe('true')
    expectValidTablistLinks(wrapper.element)

    await expectNoAriaViolations(wrapper.element)
    wrapper.unmount()
  })

  it('MigrationView exposes keyboard tablist + tabpanel links and passes axe-core', async () => {
    const wrapper = mount(MigrationView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    expectValidTablistLinks(wrapper.element)
    const singleTab = wrapper.find('[data-testid="mode-single-source"]')
    expect(singleTab.attributes('aria-selected')).toBe('true')
    await singleTab.trigger('keydown', { key: 'End' })
    await nextTick()
    expect(wrapper.find('[data-testid="mode-multi-source"]').attributes('aria-selected')).toBe('true')
    await wrapper.find('[data-testid="mode-multi-source"]').trigger('keydown', { key: 'Home' })
    await nextTick()
    expect(wrapper.find('[data-testid="mode-single-source"]').attributes('aria-selected')).toBe('true')
    expectValidTablistLinks(wrapper.element)

    await expectNoAriaViolations(wrapper.element)
    wrapper.unmount()
  })

  it('SettingsView exposes keyboard tablist + tabpanel links and passes axe-core', async () => {
    const wrapper = mount(SettingsView, {
      attachTo: document.body,
      global: {
        stubs: {
          SettingsGeneral: true,
          SettingsAppearance: true,
          SettingsComposition: true,
          SettingsServices: true,
          SettingsQuality: true,
          SettingsMetadata: true,
          SettingsLyrics: true,
          SettingsLyricsCredentials: true,
          SettingsProcessing: true,
          SettingsDownloads: true,
          SettingsFolders: true,
          SettingsSync: true,
          SettingsBackup: true,
          SettingsAdvanced: true,
        },
      },
    })
    await flushPromises()
    await nextTick()

    expectValidTablistLinks(wrapper.element)
    const allGroup = wrapper.find('[data-testid="settings-group-all"]')
    await allGroup.trigger('keydown', { key: 'End' })
    await flushPromises()
    await nextTick()
    const tabs = wrapper.findAll('[role="tab"]')
    expect(tabs[tabs.length - 1].attributes('aria-selected')).toBe('true')
    expectValidTablistLinks(wrapper.element)

    await expectNoAriaViolations(wrapper.element)
    wrapper.unmount()
  })
})

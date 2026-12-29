/**
 * Accessibility and contract tests for shared AppIcon and IconButton primitives
 * and the migrated global shell/UI components (WCAG 2.2 SC 1.1.1 & SC 4.1.2).
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import axe from 'axe-core'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ICON_SIZES } from '@/design/icons'
import IconButton from '@/components/IconButton.vue'
import AppHeader from '@/components/shell/AppHeader.vue'
import AppSidebar from '@/components/shell/AppSidebar.vue'
import { NAV_GROUPS } from '@/components/shell/navigation'
import ToastNotifications from '@/components/ToastNotifications.vue'
import StatusBar from '@/components/StatusBar.vue'
import PathSelector from '@/components/settings/PathSelector.vue'
import { useToast } from '@/composables/useToast'
import { resetGlobalTasks } from '@/composables/useGlobalTasks'
import { useEventBus } from '@/composables/useEventBus'
import { resetMocks } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), back: vi.fn(), forward: vi.fn() }),
  useRoute: () => ({ path: '/library', fullPath: '/library', query: {}, params: {} }),
}))

async function runAxeRules(container: HTMLElement, rules: string[]) {
  const results = await axe.run(container, {
    runOnly: { type: 'rule', values: rules },
  })
  return results.violations
}

function assertAllIconsHidden(container: HTMLElement) {
  const icons = Array.from(container.querySelectorAll('.material-symbols-outlined'))
  expect(icons.length).toBeGreaterThan(0)
  for (const icon of icons) {
    expect(icon.getAttribute('aria-hidden')).toBe('true')
  }
}

describe('AppIcon primitive', () => {
  it('renders a Material Symbols span with aria-hidden="true" by default', () => {
    const wrapper = mount(AppIcon, {
      props: { name: 'library_music' },
      attrs: { class: 'text-sm text-ink-2' },
    })
    const span = wrapper.get('span')
    expect(span.classes()).toContain('material-symbols-outlined')
    expect(span.classes()).toContain('text-sm')
    expect(span.classes()).toContain('text-ink-2')
    expect(span.attributes('aria-hidden')).toBe('true')
    expect(span.text()).toBe('library_music')
  })

  it('exposes role="img" and aria-label while omitting aria-hidden when label is provided', () => {
    const wrapper = mount(AppIcon, {
      props: { name: 'warning', label: 'Warning' },
    })
    const span = wrapper.get('span')
    expect(span.attributes('aria-hidden')).toBeUndefined()
    expect(span.attributes('role')).toBe('img')
    expect(span.attributes('aria-label')).toBe('Warning')
  })

  it('applies ICON_SIZES token via inline fontSize for default and explicit size props', () => {
    const defaultWrapper = mount(AppIcon, { props: { name: 'library_music' } })
    expect(defaultWrapper.get('span').attributes('style')).toContain(`font-size: ${ICON_SIZES.sm}`)

    const largeWrapper = mount(AppIcon, { props: { name: 'restart_alt', size: 'lg' } })
    expect(largeWrapper.get('span').attributes('style')).toContain(`font-size: ${ICON_SIZES.lg}`)
  })

  it('toggles font-variation-settings fill and weight when active changes', async () => {
    const wrapper = mount(AppIcon, {
      props: { name: 'library_music', active: false },
    })
    expect(wrapper.get('span').attributes('style')).toContain("'FILL' 0")
    expect(wrapper.get('span').attributes('style')).toContain('--icon-weight-default')

    await wrapper.setProps({ active: true })
    expect(wrapper.get('span').attributes('style')).toContain("'FILL' 1")
    expect(wrapper.get('span').attributes('style')).toContain('--icon-weight-active')
  })
})

describe('IconButton primitive', () => {
  afterEach(() => {
    vi.restoreAllMocks()
    document.body.innerHTML = ''
  })

  it('renders a native button with required aria-label, title, and hidden AppIcon', async () => {
    const wrapper = mount(IconButton, {
      props: {
        label: 'Dismiss notification',
        icon: 'close',
        iconSize: 'xs',
        iconClass: 'text-ink-2',
        ariaExpanded: false,
        ariaHaspopup: 'true',
        ariaControls: 'panel-id',
      },
      attrs: { class: 'p-1 rounded' },
      attachTo: document.body,
    })

    const button = wrapper.get('button')
    expect(button.attributes('type')).toBe('button')
    expect(button.attributes('aria-label')).toBe('Dismiss notification')
    expect(button.attributes('title')).toBe('Dismiss notification')
    expect(button.attributes('aria-expanded')).toBe('false')
    expect(button.attributes('aria-haspopup')).toBe('true')
    expect(button.attributes('aria-controls')).toBe('panel-id')
    expect(button.classes()).toContain('p-1')
    expect(button.classes()).toContain('rounded')

    const icon = button.get('.material-symbols-outlined')
    expect(icon.text()).toBe('close')
    expect(icon.attributes('aria-hidden')).toBe('true')
    expect(icon.classes()).toContain('text-ink-2')
    expect(icon.attributes('style')).toContain(`font-size: ${ICON_SIZES.xs}`)

    const violations = await runAxeRules(wrapper.element as HTMLElement, ['button-name'])
    expect(violations).toEqual([])
    wrapper.unmount()
  })

  it('supports distinct tooltip text while keeping aria-label clean', () => {
    const wrapper = mount(IconButton, {
      props: {
        label: 'Search',
        tooltip: 'Search (Ctrl+F)',
        icon: 'search',
        disabled: true,
      },
    })
    const button = wrapper.get('button')
    expect(button.attributes('aria-label')).toBe('Search')
    expect(button.attributes('title')).toBe('Search (Ctrl+F)')
    expect(button.attributes('disabled')).toBeDefined()
  })

  it('warns in dev mode when label is blank', () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    mount(IconButton, { props: { label: '   ', icon: 'close' } })
    expect(warnSpy).toHaveBeenCalledWith(
      expect.stringContaining('Non-empty `label` prop is required'.toLowerCase().slice(4)),
    )
  })

  it('exposes focus() to focus the underlying button element', () => {
    const wrapper = mount(IconButton, {
      props: { label: 'Notifications', icon: 'notifications' },
      attachTo: document.body,
    })
    wrapper.vm.focus()
    expect(document.activeElement).toBe(wrapper.get('button').element)
    wrapper.unmount()
  })

  it('hiding icon ligatures via AppIcon exposes unlabeled raw buttons to axe-core', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)
    const unlabeled = mount(
      {
        components: { AppIcon },
        template: '<button type="button"><AppIcon name="close" /></button>',
      },
      { attachTo: host },
    )
    const violations = await runAxeRules(host, ['button-name'])
    expect(violations.map((v) => v.id)).toContain('button-name')
    unlabeled.unmount()
  })
})

describe('Migrated global shell and components accessibility', () => {
  beforeEach(() => {
    document.body.innerHTML = ''
    resetMocks()
    resetGlobalTasks()
    useEventBus().offAll()
    const { toasts, dismiss, clearAllHistory } = useToast()
    toasts.value.forEach((t) => dismiss(t.id))
    clearAllHistory()
  })

  afterEach(() => {
    vi.restoreAllMocks()
    resetGlobalTasks()
    useEventBus().offAll()
    document.body.innerHTML = ''
  })

  it('AppHeader exposes Notifications label, aria-expanded, aria-haspopup, and hides all icons', async () => {
    const wrapper = mount(AppHeader, {
      props: { overlay: true, navOpen: false },
      global: {
        stubs: {
          RouterLink: {
            props: ['to'],
            template: '<a :href="to"><slot /></a>',
          },
        },
      },
      attachTo: document.body,
    })

    const bell = wrapper.get('.notification-bell-btn')
    expect(bell.attributes('type')).toBe('button')
    expect(bell.attributes('aria-label')).toBe('Notifications')
    expect(bell.attributes('title')).toBe('Notifications')
    expect(bell.attributes('aria-haspopup')).toBe('true')
    expect(bell.attributes('aria-expanded')).toBe('false')

    await bell.trigger('click')
    await nextTick()
    expect(bell.attributes('aria-expanded')).toBe('true')
    assertAllIconsHidden(wrapper.element as HTMLElement)

    const violations = await runAxeRules(wrapper.element as HTMLElement, ['button-name', 'link-name'])
    expect(violations).toEqual([])
    wrapper.unmount()
  })

  it('AppSidebar exposes programmatic aria-label on all collapsed links and hides all icons', async () => {
    const wrapper = mount(AppSidebar, {
      props: { collapsed: true, overlay: false, routePath: '/library', track: null },
      global: {
        stubs: {
          SidebarPlayerDock: true,
          RouterLink: {
            props: ['to'],
            template: '<a :href="to"><slot /></a>',
          },
        },
      },
      attachTo: document.body,
    })

    const expectedLabels = NAV_GROUPS.flatMap((g) => g.items.map((i) => i.label))
    const navLinks = wrapper.findAll('nav a')
    expect(navLinks).toHaveLength(expectedLabels.length)
    for (const [idx, link] of navLinks.entries()) {
      expect(link.attributes('aria-label')).toBe(expectedLabels[idx])
    }

    const toggle = wrapper.get('[data-testid="nav-drawer-toggle"]')
    expect(toggle.attributes('aria-label')).toBe('Expand sidebar')
    assertAllIconsHidden(wrapper.element as HTMLElement)

    const violations = await runAxeRules(wrapper.element as HTMLElement, ['button-name', 'link-name'])
    expect(violations).toEqual([])
    wrapper.unmount()
  })

  it('ToastNotifications dismiss button has accessible name and hides its close icon', async () => {
    const wrapper = mount(ToastNotifications, { attachTo: document.body })
    useToast().error('Sync failed', 'Network timeout')
    await flushPromises()

    const closeBtn = wrapper.get('.toast-close')
    expect(closeBtn.attributes('type')).toBe('button')
    expect(closeBtn.attributes('aria-label')).toBe('Dismiss notification')
    expect(closeBtn.attributes('title')).toBe('Dismiss notification')
    assertAllIconsHidden(wrapper.element as HTMLElement)

    const violations = await runAxeRules(wrapper.element as HTMLElement, ['button-name'])
    expect(violations).toEqual([])
    wrapper.unmount()
  })

  it('StatusBar popover close buttons expose accessible names and hide all icons', async () => {
    const wrapper = mount(StatusBar, {
      global: { stubs: { FullscreenPlayer: true } },
      attachTo: document.body,
    })
    await flushPromises()

    const cases = [
      { trigger: '.sync-status', expectedLabel: 'Close background processes' },
      { trigger: '.network-status', expectedLabel: 'Close network status' },
      { trigger: '.storage-info', expectedLabel: 'Close storage details' },
    ] as const

    for (const { trigger, expectedLabel } of cases) {
      await wrapper.get(trigger).trigger('click')
      await nextTick()

      const closeBtn = wrapper.get(`.status-popover button[aria-label="${expectedLabel}"]`)
      expect(closeBtn.attributes('type')).toBe('button')
      expect(closeBtn.attributes('title')).toBe(expectedLabel)
      expect(closeBtn.get('.material-symbols-outlined').attributes('aria-hidden')).toBe('true')
      assertAllIconsHidden(wrapper.element as HTMLElement)

      const violations = await runAxeRules(wrapper.element as HTMLElement, ['button-name'])
      expect(violations).toEqual([])

      await closeBtn.trigger('click')
      await nextTick()
    }

    wrapper.unmount()
  })

  it('PathSelector reset button exposes accessible name and hides all Material Symbols icons', async () => {
    const wrapper = mount(PathSelector, {
      props: {
        label: 'Music Library',
        modelValue: 'relative/path',
        defaultPath: '/music',
        hasReset: true,
      },
      attachTo: document.body,
    })
    await flushPromises()

    const resetBtn = wrapper.get('button[aria-label="Reset to Default Path"]')
    expect(resetBtn.attributes('type')).toBe('button')
    expect(resetBtn.attributes('title')).toBe('Reset to Default Path')
    expect(resetBtn.get('.material-symbols-outlined').attributes('aria-hidden')).toBe('true')
    assertAllIconsHidden(wrapper.element as HTMLElement)

    const violations = await runAxeRules(wrapper.element as HTMLElement, ['button-name'])
    expect(violations).toEqual([])
    wrapper.unmount()
  })
})

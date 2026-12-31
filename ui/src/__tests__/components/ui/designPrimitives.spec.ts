import { afterEach, describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import {
  BaseModal,
  PopoverPanel,
  ProgressBar,
  SegmentedTabs,
  SelectionBar,
  ShellBanner,
  WorkspaceSplit,
} from '@/components/ui'

afterEach(() => {
  document.body.innerHTML = ''
})

describe('BaseModal placements and flush mode', () => {
  it('renders right-drawer placement with tokenized card class', async () => {
    const wrapper = mount(BaseModal, {
      props: { title: 'Settings', open: true, placement: 'right', cardClass: 'drawer-test' },
      attachTo: document.body,
    })
    await nextTick()
    const backdrop = document.querySelector('.modal-backdrop')!
    const card = document.querySelector('[role="dialog"]')!
    expect(backdrop.classList.contains('is-placement-right')).toBe(true)
    expect(card.classList.contains('is-placement-right')).toBe(true)
    expect(card.classList.contains('drawer-test')).toBe(true)
    wrapper.unmount()
  })

  it('supports top placement, hideHeader aria-label, cardTestid, and flushBody', async () => {
    const wrapper = mount(BaseModal, {
      props: {
        title: 'Quick Search',
        open: true,
        placement: 'top',
        hideHeader: true,
        flushBody: true,
        cardTestid: 'quick-search-card',
      },
      attachTo: document.body,
    })
    await nextTick()
    const card = document.querySelector('[data-testid="quick-search-card"]')!
    expect(card.getAttribute('aria-label')).toBe('Quick Search')
    expect(card.getAttribute('aria-labelledby')).toBeNull()
    expect(document.querySelector('.modal-header')).toBeNull()
    expect(document.querySelector('.modal-body')!.classList.contains('is-flush')).toBe(true)
    expect(document.querySelector('.modal-backdrop')!.classList.contains('is-placement-top')).toBe(true)
    wrapper.unmount()
  })

  it('supports left-drawer placement, traps Tab, marks #app inert, and restores trigger focus', async () => {
    const appRoot = document.createElement('div')
    appRoot.id = 'app'
    const trigger = document.createElement('button')
    trigger.type = 'button'
    trigger.textContent = 'Open menu'
    appRoot.appendChild(trigger)
    document.body.appendChild(appRoot)
    trigger.focus()
    expect(document.activeElement).toBe(trigger)

    const wrapper = mount(BaseModal, {
      props: {
        title: 'Main navigation',
        open: true,
        placement: 'left' as const,
        hideHeader: true,
        flushBody: true,
        'onUpdate:open': (v: boolean) => wrapper.setProps({ open: v }),
      },
      slots: {
        default: '<button id="first-nav" type="button">First</button><button id="last-nav" type="button">Last</button>',
      },
      attachTo: appRoot,
    })
    await nextTick()
    await nextTick()

    const backdrop = document.querySelector('.modal-backdrop')!
    const card = document.querySelector('[role="dialog"]')!
    expect(backdrop.classList.contains('is-placement-left')).toBe(true)
    expect(card.classList.contains('is-placement-left')).toBe(true)
    expect(appRoot.hasAttribute('inert')).toBe(true)

    const first = document.getElementById('first-nav')!
    const last = document.getElementById('last-nav')!
    expect(document.activeElement).toBe(first)

    // Shift+Tab from first wraps to last
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, cancelable: true, bubbles: true }))
    expect(document.activeElement).toBe(last)

    // Tab from last wraps to first
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', cancelable: true, bubbles: true }))
    expect(document.activeElement).toBe(first)

    // Escape closes and restores focus to trigger
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true }))
    await nextTick()
    await nextTick()
    expect(appRoot.hasAttribute('inert')).toBe(false)
    expect(document.activeElement).toBe(trigger)

    wrapper.unmount()
  })
})

describe('ProgressBar', () => {
  it('clamps determinate values and exposes progressbar aria attributes', () => {
    const wrapper = mount(ProgressBar, { props: { value: 145, label: 'Queue progress', showPercent: true } })
    const bar = wrapper.get('[role="progressbar"]')
    expect(bar.attributes('aria-valuenow')).toBe('100')
    expect(bar.attributes('aria-label')).toBe('Queue progress')
    expect(wrapper.find('.progress-percent').text()).toBe('100%')

    const low = mount(ProgressBar, { props: { value: -10 } })
    expect(low.get('[role="progressbar"]').attributes('aria-valuenow')).toBe('0')
  })

  it('omits aria-valuenow when indeterminate', () => {
    const wrapper = mount(ProgressBar, { props: { indeterminate: true, size: 'sm' } })
    const bar = wrapper.get('[role="progressbar"]')
    expect(bar.attributes('aria-valuenow')).toBeUndefined()
    expect(bar.classes()).toContain('is-sm')
    expect(wrapper.find('.progress-fill').classes()).toContain('is-indeterminate')
  })
})

describe('PopoverPanel', () => {
  it('closes via Escape and close button when open', async () => {
    const wrapper = mount(PopoverPanel, {
      props: { open: true, title: 'Background Processes' },
      slots: { default: '<p>Active</p>' },
    })
    expect(wrapper.find('[role="dialog"]').exists()).toBe(true)

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    expect(wrapper.emitted('update:open')?.[0]).toEqual([false])
    expect(wrapper.emitted('close')).toHaveLength(1)

    await wrapper.get('.popover-close').trigger('click')
    expect(wrapper.emitted('close')).toHaveLength(2)
  })

  it('moves focus into panel on open, restores on Escape/close, and skips restore on outside pointerdown', async () => {
    const trigger = document.createElement('button')
    trigger.type = 'button'
    trigger.textContent = 'Trigger'
    const outside = document.createElement('button')
    outside.type = 'button'
    outside.textContent = 'Outside'
    document.body.append(trigger, outside)
    trigger.focus()

    const wrapper = mount(PopoverPanel, {
      props: {
        open: false,
        title: 'Details',
        closeLabel: 'Close details',
        'onUpdate:open': (v: boolean) => wrapper.setProps({ open: v }),
      },
      slots: { default: '<button id="inner-btn" type="button">Inner</button>' },
      attachTo: document.body,
    })

    // Open -> focus enters panel
    await wrapper.setProps({ open: true })
    await nextTick()
    expect(wrapper.get('.popover-panel').element.contains(document.activeElement)).toBe(true)

    // Escape -> focus returns to trigger
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true }))
    await nextTick()
    expect(document.activeElement).toBe(trigger)

    // Re-open -> close button click restores focus to trigger
    await wrapper.setProps({ open: true })
    await nextTick()
    expect(wrapper.get('.popover-panel').element.contains(document.activeElement)).toBe(true)
    await wrapper.get('.popover-close').trigger('click')
    await nextTick()
    expect(document.activeElement).toBe(trigger)

    // Re-open -> outside pointerdown skips focus restoration so clicked element keeps focus
    await wrapper.setProps({ open: true })
    await nextTick()
    outside.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    outside.focus()
    await wrapper.setProps({ open: false })
    await nextTick()
    expect(document.activeElement).toBe(outside)

    wrapper.unmount()
  })

  it('focuses tabindex="-1" root when no focusable child exists and supports fixed coordinates', async () => {
    const wrapper = mount(PopoverPanel, {
      props: {
        open: true,
        hideClose: true,
        ariaLabel: 'Read-only popover',
        position: 'fixed',
        x: 120,
        y: 240,
      },
      slots: { default: '<p>Static info</p>' },
      attachTo: document.body,
    })
    await nextTick()

    const panel = wrapper.get('.popover-panel')
    expect(panel.attributes('role')).toBe('dialog')
    expect(panel.attributes('aria-label')).toBe('Read-only popover')
    expect(panel.attributes('tabindex')).toBe('-1')
    expect(panel.classes()).toContain('is-fixed')
    expect((panel.element as HTMLElement).style.left).toBe('120px')
    expect((panel.element as HTMLElement).style.top).toBe('240px')
    expect(document.activeElement).toBe(panel.element)

    wrapper.unmount()
  })
})

describe('SelectionBar', () => {
  it('hides at count 0 and emits clear when active', async () => {
    const empty = mount(SelectionBar, { props: { count: 0 } })
    expect(empty.find('[data-testid="selection-bar"]').exists()).toBe(false)

    const active = mount(SelectionBar, { props: { count: 4, label: 'Tracks selected' } })
    expect(active.find('[data-testid="selection-bar"]').exists()).toBe(true)
    await active.get('button').trigger('click')
    expect(active.emitted('clear')).toHaveLength(1)
  })
})

describe('ShellBanner', () => {
  it('uses alert role for errors, status otherwise, and emits dismiss', async () => {
    const info = mount(ShellBanner, { props: { tone: 'info' }, slots: { default: 'Notice' } })
    expect(info.attributes('role')).toBe('status')

    const err = mount(ShellBanner, { props: { tone: 'error', dismissible: true }, slots: { default: 'Failure' } })
    expect(err.attributes('role')).toBe('alert')
    await err.get('.shell-banner__dismiss').trigger('click')
    expect(err.emitted('dismiss')).toHaveLength(1)
  })
})

describe('SegmentedTabs', () => {
  const items = [
    { value: 'all', label: 'All', count: 12 },
    { value: 'active', label: 'Active' },
    { value: 'done', label: 'Done' },
  ]

  it('supports click and ArrowRight/Home/End keyboard navigation', async () => {
    const clicked = mount(SegmentedTabs, {
      props: { items, modelValue: 'all', label: 'View filter' },
    })
    const clickTabs = clicked.findAll('[role="tab"]')
    expect(clickTabs[0].attributes('aria-selected')).toBe('true')
    expect(clickTabs[0].attributes('tabindex')).toBe('0')
    expect(clickTabs[1].attributes('tabindex')).toBe('-1')
    await clickTabs[1].trigger('click')
    expect(clicked.emitted('update:modelValue')?.[0]).toEqual(['active'])

    const wrapper = mount(SegmentedTabs, {
      props: {
        items,
        modelValue: 'all',
        label: 'View filter',
        'onUpdate:modelValue': (value: string) => wrapper.setProps({ modelValue: value }),
      },
    })
    const tabs = wrapper.findAll('[role="tab"]')
    await tabs[0].trigger('keydown', { key: 'ArrowRight' })
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual(['active'])

    await tabs[1].trigger('keydown', { key: 'End' })
    expect(wrapper.emitted('update:modelValue')?.[1]).toEqual(['done'])

    await tabs[2].trigger('keydown', { key: 'Home' })
    expect(wrapper.emitted('update:modelValue')?.[2]).toEqual(['all'])
  })

  it('places the initial Tab stop on an enabled tab when the first or selected tab is disabled', () => {
    const withDisabled = [
      { value: 'first', label: 'First', disabled: true },
      { value: 'second', label: 'Second' },
      { value: 'third', label: 'Third' },
    ]
    const unmatched = mount(SegmentedTabs, {
      props: { items: withDisabled, modelValue: 'missing', label: 'View filter' },
    })
    expect(unmatched.findAll('[role="tab"]').map((t) => t.attributes('tabindex'))).toEqual(['-1', '0', '-1'])

    const selectedDisabled = mount(SegmentedTabs, {
      props: { items: withDisabled, modelValue: 'first', label: 'View filter' },
    })
    expect(selectedDisabled.findAll('[role="tab"]').map((t) => t.attributes('tabindex'))).toEqual(['-1', '0', '-1'])
  })
})

describe('WorkspaceSplit', () => {
  it('conditionally renders rail and inspector panes around main content', () => {
    const wrapper = mount(WorkspaceSplit, {
      props: { showRail: true, showInspector: false },
      slots: { rail: '<div data-pane="rail" />', default: '<div data-pane="main" />', inspector: '<div data-pane="inspector" />' },
    })
    expect(wrapper.find('[data-pane="rail"]').exists()).toBe(true)
    expect(wrapper.find('[data-pane="main"]').exists()).toBe(true)
    expect(wrapper.find('[data-pane="inspector"]').exists()).toBe(false)

    const withInspector = mount(WorkspaceSplit, {
      props: { showRail: true, showInspector: true },
      slots: { rail: '<div data-pane="rail" />', default: '<div data-pane="main" />', inspector: '<div data-pane="inspector" />' },
    })
    expect(withInspector.find('[data-pane="inspector"]').exists()).toBe(true)
  })

  it('renders labeled aside landmarks when railLabel and inspectorLabel are provided', () => {
    const wrapper = mount(WorkspaceSplit, {
      props: {
        showRail: true,
        showInspector: true,
        railLabel: 'Playlist sidebar',
        inspectorLabel: 'Track inspector',
      },
      slots: {
        rail: '<div data-pane="rail" />',
        default: '<div data-pane="main" />',
        inspector: '<div data-pane="inspector" />',
      },
    })

    const rail = wrapper.get('.workspace-split__rail')
    expect(rail.element.tagName).toBe('ASIDE')
    expect(rail.attributes('aria-label')).toBe('Playlist sidebar')

    const inspector = wrapper.get('.workspace-split__inspector')
    expect(inspector.element.tagName).toBe('ASIDE')
    expect(inspector.attributes('aria-label')).toBe('Track inspector')
  })

  it('renders non-landmark divs instead of unlabeled asides when labels are omitted or blank', () => {
    const omitted = mount(WorkspaceSplit, {
      props: { showRail: true, showInspector: true },
      slots: {
        rail: '<div data-pane="rail" />',
        default: '<div data-pane="main" />',
        inspector: '<div data-pane="inspector" />',
      },
    })

    expect(omitted.findAll('aside')).toHaveLength(0)
    expect(omitted.get('.workspace-split__rail').element.tagName).toBe('DIV')
    expect(omitted.get('.workspace-split__rail').attributes('aria-label')).toBeUndefined()
    expect(omitted.get('.workspace-split__inspector').element.tagName).toBe('DIV')
    expect(omitted.get('.workspace-split__inspector').attributes('aria-label')).toBeUndefined()

    const blank = mount(WorkspaceSplit, {
      props: { showRail: true, showInspector: true, railLabel: '   ', inspectorLabel: '' },
      slots: {
        rail: '<div data-pane="rail" />',
        default: '<div data-pane="main" />',
        inspector: '<div data-pane="inspector" />',
      },
    })

    expect(blank.findAll('aside')).toHaveLength(0)
    expect(blank.get('.workspace-split__rail').element.tagName).toBe('DIV')
    expect(blank.get('.workspace-split__rail').attributes('aria-label')).toBeUndefined()
    expect(blank.get('.workspace-split__inspector').element.tagName).toBe('DIV')
    expect(blank.get('.workspace-split__inspector').attributes('aria-label')).toBeUndefined()
  })
})

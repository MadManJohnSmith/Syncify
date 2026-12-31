/**
 * Shared state components (States & Modals): empty, error, skeleton, modal,
 * confirmation and the Downloads filter card used as the app-wide standard.
 */
import { describe, it, expect, vi, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent, h, nextTick, ref } from 'vue'
import axe from 'axe-core'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ConfirmDialog from '@/components/ui/ConfirmDialog.vue'
import FilterBar from '@/components/ui/FilterBar.vue'
import { useFocusTrap } from '@/composables/useFocusTrap'
import { resetLiveAnnouncer, useLiveAnnouncer } from '@/composables/useLiveAnnouncer'

afterEach(() => {
  document.body.innerHTML = ''
  resetLiveAnnouncer()
  vi.restoreAllMocks()
})

describe('EmptyState', () => {
  it('uses the clear-filter icon when the view is empty because of a filter', () => {
    const wrapper = mount(EmptyState, { props: { title: 'No tracks match your filters', kind: 'filtered', actionLabel: 'Clear filters' } })
    expect(wrapper.text()).toContain('No tracks match your filters')
    expect(wrapper.find('.material-symbols-outlined').text()).toBe('filter_list_off')
  })

  it('emits the action', async () => {
    const wrapper = mount(EmptyState, { props: { title: 'Your library is empty', actionLabel: 'Add folder' } })
    await wrapper.find('button').trigger('click')
    expect(wrapper.emitted('action')).toHaveLength(1)
  })
})

describe('ErrorMessage', () => {
  it('copies title, message and detail together', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    const wrapper = mount(ErrorMessage, {
      props: { title: "Couldn't load your library", message: 'Database index is locked.', detail: 'SQLITE_BUSY (5)' },
    })
    const copy = wrapper.findAll('button').find((b) => b.text().includes('Copy full message'))!
    await copy.trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith("Couldn't load your library\nDatabase index is locked.\nSQLITE_BUSY (5)")
  })

  it('hides the raw detail until asked and keeps it selectable', async () => {
    const wrapper = mount(ErrorMessage, { props: { title: 'Failed', detail: 'stack trace' } })
    expect(wrapper.find('.error-detail').exists()).toBe(false)
    await wrapper.findAll('button').find((b) => b.text() === 'Show details')!.trigger('click')
    expect(wrapper.find('.error-detail').classes()).toContain('select-text')
  })

  it('emits retry', async () => {
    const wrapper = mount(ErrorMessage, { props: { title: 'Failed', retryLabel: 'Retry' } })
    await wrapper.find('.error-button').trigger('click')
    expect(wrapper.emitted('retry')).toHaveLength(1)
  })

  it('renders an optional id on the error container and announces assertively via LiveAnnouncer', () => {
    const { assertiveMessage } = useLiveAnnouncer()
    const wrapper = mount(ErrorMessage, {
      props: { id: 'form-inline-error', title: 'Track title is required', variant: 'inline' },
    })
    const container = wrapper.find('#form-inline-error')
    expect(container.exists()).toBe(true)
    expect(container.attributes('role')).toBeUndefined()
    expect(container.text()).toContain('Track title is required')
    expect(assertiveMessage.value).toBe('Track title is required')
  })
})

describe('SkeletonRows', () => {
  it('announces loading and renders the requested count', () => {
    const wrapper = mount(SkeletonRows, { props: { count: 4, label: 'Loading system logs…' } })
    expect(wrapper.attributes('role')).toBe('status')
    expect(wrapper.text()).toContain('Loading system logs…')
    expect(wrapper.findAll('.skeleton-row')).toHaveLength(4)
  })
})

describe('BaseModal', () => {
  it('closes on Escape unless persistent', async () => {
    const wrapper = mount(BaseModal, { props: { title: 'Edit', open: true }, attachTo: document.body })
    await nextTick()
    document.querySelector('.modal-backdrop')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(wrapper.emitted('update:open')?.[0]).toEqual([false])
    wrapper.unmount()

    const sticky = mount(BaseModal, { props: { title: 'Edit', open: true, persistent: true }, attachTo: document.body })
    await nextTick()
    document.querySelector('.modal-backdrop')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(sticky.emitted('update:open')).toBeUndefined()
    sticky.unmount()
  })

  it('labels the dialog with its title', async () => {
    const wrapper = mount(BaseModal, { props: { title: 'Download all favorites', open: true }, attachTo: document.body })
    await nextTick()
    const dialog = document.querySelector('[role="dialog"]')!
    const label = document.getElementById(dialog.getAttribute('aria-labelledby')!)
    expect(label?.textContent).toBe('Download all favorites')
    wrapper.unmount()
  })

  it('closes only the topmost modal on nested Escape and respects inner .stop', async () => {
    const first = mount(BaseModal, {
      props: { title: 'First modal', open: true },
      attachTo: document.body,
    })
    const second = mount(BaseModal, {
      props: { title: 'Second modal', open: true },
      slots: {
        default: '<input id="inner-search" type="text" />',
      },
      attachTo: document.body,
    })
    await nextTick()
    await nextTick()

    // Inner handler calling stopPropagation prevents BaseModal from closing.
    const inner = document.getElementById('inner-search')!
    inner.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') e.stopPropagation()
    })
    inner.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(second.emitted('close')).toBeUndefined()
    expect(first.emitted('close')).toBeUndefined()

    // Escape on document closes only the topmost modal.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(second.emitted('close')).toHaveLength(1)
    expect(first.emitted('close')).toBeUndefined()

    await second.setProps({ open: false })
    await nextTick()

    // Next Escape closes the first modal.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    expect(first.emitted('close')).toHaveLength(1)

    second.unmount()
    first.unmount()
  })

  it('reference-counts #app inert across nested modals and restores trigger focus', async () => {
    const app = document.createElement('div')
    app.id = 'app'
    const trigger = document.createElement('button')
    trigger.type = 'button'
    trigger.textContent = 'Open settings'
    app.appendChild(trigger)
    document.body.appendChild(app)
    trigger.focus()
    expect(document.activeElement).toBe(trigger)

    const outer = mount(BaseModal, {
      props: { title: 'Outer modal', open: true },
      slots: { default: '<button type="button" id="outer-btn">Open inner</button>' },
      attachTo: document.body,
    })
    await nextTick()
    await nextTick()
    expect(app.hasAttribute('inert')).toBe(true)

    const outerBtn = document.getElementById('outer-btn') as HTMLButtonElement
    outerBtn.focus()

    const inner = mount(BaseModal, {
      props: { title: 'Inner modal', open: true },
      slots: { default: '<button type="button" id="inner-btn">Confirm</button>' },
      attachTo: document.body,
    })
    await nextTick()
    await nextTick()
    expect(app.hasAttribute('inert')).toBe(true)

    // Closing inner keeps #app inert and returns focus to outerBtn.
    await inner.setProps({ open: false })
    await nextTick()
    expect(app.hasAttribute('inert')).toBe(true)
    expect(document.activeElement).toBe(outerBtn)

    // Closing outer removes inert from #app and restores focus to trigger.
    await outer.setProps({ open: false })
    await nextTick()
    expect(app.hasAttribute('inert')).toBe(false)
    expect(document.activeElement).toBe(trigger)

    inner.unmount()
    outer.unmount()
  })

  it('wraps Tab and Shift+Tab inside the dialog and falls back to container when empty', async () => {
    const wrapper = mount(BaseModal, {
      props: { title: 'Links and controls', open: true, hideClose: true },
      slots: {
        default: '<a id="first-link" href="#docs">Docs</a><div id="mid-tab" tabindex="0">Info</div><button id="last-btn" type="button">Done</button>',
      },
      attachTo: document.body,
    })
    await nextTick()
    await nextTick()

    const first = document.getElementById('first-link')!
    const last = document.getElementById('last-btn')!
    expect(document.activeElement).toBe(first)

    // Shift+Tab from first wraps to last.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true }))
    expect(document.activeElement).toBe(last)

    // Tab from last wraps to first.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }))
    expect(document.activeElement).toBe(first)
    wrapper.unmount()

    // Empty dialog (no focusable children) focuses the dialog card itself.
    const empty = mount(BaseModal, {
      props: { title: 'Read-only notice', open: true, hideClose: true },
      slots: { default: '<p>Just text</p>' },
      attachTo: document.body,
    })
    await nextTick()
    await nextTick()
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!
    expect(document.activeElement).toBe(dialog)
    empty.unmount()
  })

  it('allows disabling Tab trapping via trapTab=false while still restoring focus', async () => {
    const trigger = document.createElement('button')
    trigger.type = 'button'
    trigger.textContent = 'Palette'
    document.body.appendChild(trigger)
    trigger.focus()

    const wrapper = mount(BaseModal, {
      props: { title: 'Custom Tab', open: true, hideClose: true, trapTab: false },
      slots: { default: '<button id="only-btn" type="button">Action</button>' },
      attachTo: document.body,
    })
    await nextTick()
    await nextTick()

    const tabEvent = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    document.dispatchEvent(tabEvent)
    expect(tabEvent.defaultPrevented).toBe(false)

    await wrapper.setProps({ open: false })
    await nextTick()
    expect(document.activeElement).toBe(trigger)
    wrapper.unmount()
  })

  it('passes axe-core dialog accessibility checks for dialog, alertdialog, and hideHeader modes', async () => {
    const axeOptions = { rules: { 'color-contrast': { enabled: false } } }

    const standard = mount(BaseModal, {
      props: { title: 'Edit metadata', subtitle: 'Changes save locally.', open: true },
      slots: { default: '<button type="button">Save</button>' },
      attachTo: document.body,
    })
    await nextTick()
    const standardResults = await axe.run(document.querySelector('[role="dialog"]')!, axeOptions)
    expect(standardResults.violations).toEqual([])
    standard.unmount()

    const headerless = mount(BaseModal, {
      props: { title: 'Command Palette', hideHeader: true, open: true },
      slots: { default: '<input type="text" aria-label="Search commands" />' },
      attachTo: document.body,
    })
    await nextTick()
    const headerlessResults = await axe.run(document.querySelector('[role="dialog"]')!, axeOptions)
    expect(headerlessResults.violations).toEqual([])
    headerless.unmount()

    const confirm = mount(ConfirmDialog, {
      props: { title: 'Delete playlist?', message: 'This cannot be undone.', tone: 'danger', open: true },
      attachTo: document.body,
    })
    await nextTick()
    const confirmResults = await axe.run(document.querySelector('[role="alertdialog"]')!, axeOptions)
    expect(confirmResults.violations).toEqual([])
    confirm.unmount()
  })
})

describe('useFocusTrap', () => {
  it('does not mark #app inert when the dialog lives inside #app', async () => {
    const app = document.createElement('div')
    app.id = 'app'
    document.body.appendChild(app)

    const Host = defineComponent({
      setup() {
        const root = ref<HTMLElement | null>(null)
        const active = ref(true)
        useFocusTrap(root, active)
        return () => h('div', { ref: root, role: 'dialog', tabindex: '-1' }, [
          h('button', { type: 'button' }, 'Continue'),
        ])
      },
    })

    const wrapper = mount(Host, { attachTo: app })
    await nextTick()
    await nextTick()
    expect(app.hasAttribute('inert')).toBe(false)
    wrapper.unmount()
  })
})

describe('ConfirmDialog', () => {
  it('a destructive confirm uses the solid red button and emits confirm', async () => {
    const wrapper = mount(ConfirmDialog, {
      props: { title: 'Remove 14 tracks from library?', confirmLabel: 'Remove tracks', tone: 'danger', open: true },
      attachTo: document.body,
    })
    await nextTick()
    const confirm = Array.from(document.querySelectorAll('button')).find((b) => b.textContent?.includes('Remove tracks'))!
    expect(confirm.className).toContain('is-danger')
    confirm.click()
    expect(wrapper.emitted('confirm')).toHaveLength(1)
    wrapper.unmount()
  })
})

describe('FilterBar', () => {
  const options = [
    { value: 'all', label: 'All Queue', icon: 'layers' as const, count: 30016 },
    { value: 'failed', label: 'Failed', icon: 'error_outline' as const, count: 12 },
  ]

  it('formats counts inside the label and marks the selected pill', () => {
    const wrapper = mount(FilterBar, { props: { options, modelValue: 'all', label: 'Queue filter' } })
    const tabs = wrapper.findAll('[role="tab"]')
    expect(tabs[0].text()).toContain('All Queue (30,016)')
    expect(tabs[0].attributes('aria-selected')).toBe('true')
    expect(tabs[1].attributes('aria-selected')).toBe('false')
  })

  it('selects with a click and with the arrow keys', async () => {
    const wrapper = mount(FilterBar, { props: { options, modelValue: 'all', label: 'Queue filter' } })
    await wrapper.findAll('[role="tab"]')[1].trigger('click')
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual(['failed'])

    const keyboard = mount(FilterBar, { props: { options, modelValue: 'failed', label: 'Queue filter' } })
    await keyboard.findAll('[role="tab"]')[1].trigger('keydown', { key: 'ArrowRight' })
    expect(keyboard.emitted('update:modelValue')?.[0]).toEqual(['all'])
  })
})

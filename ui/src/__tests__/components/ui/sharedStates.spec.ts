/**
 * Shared state components (States & Modals): empty, error, skeleton, modal,
 * confirmation and the Downloads filter card used as the app-wide standard.
 */
import { describe, it, expect, vi, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ConfirmDialog from '@/components/ui/ConfirmDialog.vue'
import FilterBar from '@/components/ui/FilterBar.vue'

afterEach(() => {
  document.body.innerHTML = ''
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

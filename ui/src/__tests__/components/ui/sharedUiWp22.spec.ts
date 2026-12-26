/**
 * QA WP-22: shared primitives — the Filters popover (C-54), destructive dialog
 * focus (X-69), backdrop on confirmations (C-59) and tab arrow keys (C-55).
 */
import { afterEach, describe, it, expect } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import { h, nextTick } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ConfirmDialog from '@/components/ui/ConfirmDialog.vue'
import FilterBar from '@/components/ui/FilterBar.vue'
import PageHeader from '@/components/ui/PageHeader.vue'
import { onViewTabsKeydown } from '@/utils/viewTabsKeyboard'

let mounted: VueWrapper<any> | null = null
afterEach(() => {
    mounted?.unmount()
    mounted = null
    document.body.innerHTML = ''
})

function filterBar(moreCount: number) {
    mounted = mount(FilterBar, {
        attachTo: document.body,
        props: { label: 'Filters', moreCount },
        slots: { more: () => h('select', { 'data-testid': 'extra' }, [h('option', 'a')]) },
    })
    return mounted
}

describe('FilterBar "Filters" popover (C-54)', () => {
    it('keeps the extra filters closed until the button opens them, then focuses the first', async () => {
        const bar = filterBar(0)
        expect(bar.find('[data-testid="extra"]').exists()).toBe(false)
        await bar.find('[data-testid="filter-more"]').trigger('click')
        await nextTick()
        expect(document.activeElement).toBe(bar.find('[data-testid="extra"]').element)
    })

    it('closes with Escape and returns focus to the button', async () => {
        const bar = filterBar(0)
        const trigger = bar.find('[data-testid="filter-more"]')
        await trigger.trigger('click')
        await nextTick()
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
        await nextTick()
        await nextTick()
        expect(trigger.attributes('aria-expanded')).toBe('false')
        expect(document.activeElement).toBe(trigger.element)
    })

    it('closes on a pointer press outside', async () => {
        const bar = filterBar(0)
        const trigger = bar.find('[data-testid="filter-more"]')
        await trigger.trigger('click')
        await nextTick()
        document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))
        await nextTick()
        expect(trigger.attributes('aria-expanded')).toBe('false')
    })

    it('counts the filters in use and offers to clear them', async () => {
        const bar = filterBar(2)
        const trigger = bar.find('[data-testid="filter-more"]')
        expect(trigger.attributes('data-active')).toBe('2')
        await trigger.trigger('click')
        await bar.find('[data-testid="filter-more-clear"]').trigger('click')
        expect(bar.emitted('clear-more')).toHaveLength(1)
    })
})

describe('destructive dialogs', () => {
    it.each([
        ['danger', 'dialog-cancel'],
        ['default', 'dialog-confirm'],
    ] as const)('a %s ConfirmDialog opens with focus on %s', async (tone, focused) => {
        mounted = mount(ConfirmDialog, { attachTo: document.body, props: { title: 'Remove?', tone, open: true } })
        await nextTick()
        await nextTick()
        expect(document.activeElement?.classList.contains(focused)).toBe(true)
    })

    it('a static backdrop ignores clicks while Escape still closes (C-59)', async () => {
        mounted = mount(BaseModal, { attachTo: document.body, props: { title: 'Merge?', open: true, staticBackdrop: true } })
        await nextTick()
        const backdrop = document.querySelector<HTMLElement>('.modal-backdrop')!
        backdrop.click()
        expect(mounted.emitted('close')).toBeUndefined()
        backdrop.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
        expect(mounted.emitted('close')).toHaveLength(1)
    })
})

describe('PageHeader (X-43)', () => {
    it('names the full title in a tooltip, for when it is cut', () => {
        mounted = mount(PageHeader, { props: { icon: 'library_music', title: 'A very long page title' } })
        expect(mounted.find('h1').attributes('title')).toBe('A very long page title')
    })
})

describe('view tabs keyboard (C-55)', () => {
    it('arrows, Home and End select and focus the next enabled tab', async () => {
        const selected: string[] = []
        mounted = mount(
            {
                render: () =>
                    h('div', { role: 'tablist', onKeydown: onViewTabsKeydown }, ['a', 'b', 'c'].map((id) =>
                        h('button', { role: 'tab', id, disabled: id === 'b', onClick: () => selected.push(id) }, id),
                    )),
            },
            { attachTo: document.body },
        )
        await mounted.find('#a').trigger('keydown', { key: 'ArrowRight' })
        await mounted.find('#c').trigger('keydown', { key: 'ArrowRight' })
        await mounted.find('#a').trigger('keydown', { key: 'End' })
        await mounted.find('#c').trigger('keydown', { key: 'Home' })
        expect(selected).toEqual(['c', 'a', 'c', 'a'])
        expect(document.activeElement?.id).toBe('a')
    })
})

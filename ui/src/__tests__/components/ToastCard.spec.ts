/**
 * The toast card rules from States & Modals: text is selectable, long text
 * expands, errors offer "Copy full message", a click on the body never closes
 * a toast, and keyboard focus pauses the timer like hover does.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import ToastNotifications from '@/components/ToastNotifications.vue'
import { useToast } from '@/composables/useToast'

function reset() {
    const { toasts, dismiss, clearAllHistory } = useToast()
    toasts.value.forEach((t) => dismiss(t.id))
    clearAllHistory()
}

describe('Toast card', () => {
    beforeEach(() => {
        document.body.innerHTML = ''
        reset()
    })
    afterEach(() => {
        vi.restoreAllMocks()
        reset()
    })

    it('copies the title and description of an error', async () => {
        const writeText = vi.fn().mockResolvedValue(undefined)
        Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
        const wrapper = mount(ToastNotifications, { attachTo: document.body })
        useToast().error('Download failed', 'Network timeout after 30 s')
        await flushPromises()

        const copy = wrapper.findAll('button').find((b) => b.text().includes('Copy full message'))
        expect(copy).toBeTruthy()
        await copy!.trigger('click')
        await flushPromises()
        expect(writeText).toHaveBeenCalledWith('Download failed\nNetwork timeout after 30 s')
        expect(wrapper.text()).toContain('Copied')
        wrapper.unmount()
    })

    it('does not offer copy on a success toast', async () => {
        const wrapper = mount(ToastNotifications, { attachTo: document.body })
        useToast().success('Saved')
        await flushPromises()
        expect(wrapper.text()).not.toContain('Copy full message')
        wrapper.unmount()
    })

    it('keeps the toast when its body is clicked', async () => {
        const wrapper = mount(ToastNotifications, { attachTo: document.body })
        useToast().info('Library scan complete', '42 new FLAC tracks indexed')
        await flushPromises()
        await wrapper.find('.toast-description').trigger('click')
        expect(useToast().toasts.value.length).toBe(1)
        await wrapper.find('.toast-close').trigger('click')
        expect(useToast().toasts.value.length).toBe(0)
        wrapper.unmount()
    })

    it('makes the description selectable and lets long text expand', async () => {
        const wrapper = mount(ToastNotifications, { attachTo: document.body })
        useToast().error('Sync failed', 'x'.repeat(200))
        await flushPromises()
        const description = wrapper.find('.toast-description')
        expect(description.classes()).toContain('select-text')
        expect(description.classes()).toContain('is-clamped')

        const toggle = wrapper.findAll('button').find((b) => b.text() === 'Show details')!
        await toggle.trigger('click')
        expect(wrapper.find('.toast-description').classes()).not.toContain('is-clamped')
        expect(toggle.attributes('aria-expanded')).toBe('true')
        wrapper.unmount()
    })

    it('pauses the timer while a control inside has keyboard focus', async () => {
        const wrapper = mount(ToastNotifications, { attachTo: document.body })
        useToast().success('Playlist synced')
        await flushPromises()
        await wrapper.find('.toast').trigger('focusin')
        expect(useToast().toasts.value[0].paused).toBe(true)
        await wrapper.find('.toast').trigger('focusout')
        expect(useToast().toasts.value[0].paused).toBe(false)
        wrapper.unmount()
    })
})

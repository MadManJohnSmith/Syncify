/**
 * Regression tests for the unified, in-app notice system (R13 + R16).
 *
 * R13: nothing may open a native dialog. confirm/alert/prompt come from
 * `@/composables/useToast` and are rendered by ToastNotifications.vue.
 * R16: every notice that can be retired on its own schedules a timer.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import ToastNotifications from '@/components/ToastNotifications.vue'
import { useToast, alert, confirm, prompt, useDialog } from '@/composables/useToast'

async function renderHost() {
    const wrapper = mount(ToastNotifications, { attachTo: document.body })
    await flushPromises()
    return wrapper
}

async function dismissAllDialogs() {
    const { dialogQueue } = useDialog()
    // dialogQueue es readonly; resolver vacía la cola en cascada.
    let guard = 0
    while (document.querySelector('.dialog-confirm') && guard++ < 20) {
        ;(document.querySelector('.dialog-confirm') as HTMLElement).click()
        await flushPromises()
    }
    void dialogQueue
}

describe('R13 — sistema unificado de avisos sin diálogos nativos', () => {
    beforeEach(async () => {
        document.body.innerHTML = ''
        const { toasts, dismiss } = useToast()
        toasts.value.forEach((t) => dismiss(t.id))
        useToast().clearAllHistory()
        await dismissAllDialogs()
    })

    afterEach(() => {
        vi.clearAllMocks()
        document.body.innerHTML = ''
    })

    it('prompt() returns the typed text', async () => {
        const wrapper = await renderHost()
        const pending = prompt('Playlist name', { defaultValue: 'Mi lista' })
        await flushPromises()

        const input = document.querySelector('.dialog-card input') as HTMLInputElement
        expect(input).not.toBeNull()
        input.value = 'Otra lista'
        input.dispatchEvent(new Event('input'))
        await flushPromises()

        ;(document.querySelector('.dialog-confirm') as HTMLElement).click()
        await expect(pending).resolves.toBe('Otra lista')
        wrapper.unmount()
    })

    it('queues several dialogs and resolves them in order', async () => {
        const wrapper = await renderHost()
        const first = confirm('One?')
        const second = confirm('Two?')
        await flushPromises()

        expect(document.body.textContent).toContain('One?')
        expect(document.body.textContent).not.toContain('Two?')

        ;(document.querySelector('.dialog-confirm') as HTMLElement).click()
        await flushPromises()
        expect(document.body.textContent).toContain('Two?')

        ;(document.querySelector('.dialog-cancel') as HTMLElement).click()
        await expect(first).resolves.toBe(true)
        await expect(second).resolves.toBe(false)
        wrapper.unmount()
    })

    it('never calls the native plugin-dialog helpers', async () => {
        const dialog = await import('@tauri-apps/plugin-dialog')
        const wrapper = await renderHost()

        confirm('No native dialog?')
        await flushPromises()
        ;(document.querySelector('.dialog-confirm') as HTMLElement).click()
        await flushPromises()

        expect(dialog.confirm).not.toHaveBeenCalled()
        expect(dialog.message).not.toHaveBeenCalled()
        wrapper.unmount()
    })
})

describe('R16 — las notificaciones se van solas', () => {
    beforeEach(() => {
        vi.useFakeTimers()
        document.body.innerHTML = ''
        const { toasts, dismiss } = useToast()
        toasts.value.forEach((t) => dismiss(t.id))
        useToast().clearAllHistory()
    })

    afterEach(() => {
        vi.useRealTimers()
        document.body.innerHTML = ''
    })

    it('an error toast dismisses itself instead of waiting for a manual close', () => {
        const { error, toasts } = useToast()
        const id = error('Worker crashed', 'The download worker stopped unexpectedly.')

        expect(toasts.value.length).toBe(1)
        vi.advanceTimersByTime(7999)
        expect(toasts.value.length).toBe(1)

        vi.advanceTimersByTime(1)
        expect(toasts.value.length).toBe(0)
        void id
    })
})
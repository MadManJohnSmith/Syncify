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
import { useToast, alert, confirm, confirmDestructive, prompt, useDialog } from '@/composables/useToast'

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

    it('confirmDestructive opens a danger dialog with an explicit confirmLabel and Cancel focused', async () => {
        const wrapper = await renderHost()
        const { confirmDestructive: dialogConfirmDestructive, activeDialog } = useDialog()
        const pending = dialogConfirmDestructive('Delete everything?', {
            title: 'Reset Database',
            confirmLabel: 'Reset database',
        })
        await flushPromises()

        expect(activeDialog.value?.variant).toBe('danger')
        expect(activeDialog.value?.confirmLabel).toBe('Reset database')
        const confirmBtn = document.querySelector<HTMLButtonElement>('.dialog-confirm')!
        const cancelBtn = document.querySelector<HTMLButtonElement>('.dialog-cancel')!
        expect(confirmBtn.classList.contains('is-danger')).toBe(true)
        expect(confirmBtn.textContent?.trim()).toBe('Reset database')
        expect(document.activeElement).toBe(cancelBtn)

        cancelBtn.click()
        await expect(pending).resolves.toBe(false)
        wrapper.unmount()
    })

    it('confirmDestructive rejects an empty confirmLabel', () => {
        expect(() => confirmDestructive('Wipe?', { title: 'Wipe', confirmLabel: '   ' })).toThrow(
            /non-empty confirmLabel/,
        )
    })
})

describe('R16 — routine notices go away on their own, errors wait to be read', () => {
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

    it('a success toast still dismisses itself', () => {
        const { success, toasts } = useToast()
        success('Playlist synced', '142 tracks')
        vi.advanceTimersByTime(2999)
        expect(toasts.value.length).toBe(1)
        vi.advanceTimersByTime(1)
        expect(toasts.value.length).toBe(0)
    })

    // Design rule (States & Modals, Dec 2026): an error carries text people
    // copy into a report, so it stays until closed. The on-screen cap and the
    // history keep a burst of errors from piling up.
    it('an error toast stays until the user closes it', () => {
        const { error, toasts, dismiss } = useToast()
        const id = error('Worker crashed', 'The download worker stopped unexpectedly.')

        vi.advanceTimersByTime(60_000)
        expect(toasts.value.length).toBe(1)

        dismiss(id)
        expect(toasts.value.length).toBe(0)
    })

    it('a failed progress toast also stays until closed', () => {
        const { progress, completeProgress, toasts } = useToast()
        const id = progress('Downloading album', 25)
        completeProgress(id, false, 'Download failed')

        vi.advanceTimersByTime(60_000)
        expect(toasts.value.map((t) => t.type)).toEqual(['error'])
    })

    it('keeps at most three toasts on screen, newest first', () => {
        const { error, toasts } = useToast()
        for (const n of [1, 2, 3, 4]) error(`Error ${n}`)
        expect(toasts.value.map((t) => t.title)).toEqual(['Error 4', 'Error 3', 'Error 2'])
        expect(useToast().history.value.length).toBe(4)
    })
})

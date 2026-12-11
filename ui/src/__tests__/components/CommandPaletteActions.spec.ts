/**
 * Audit 2 regression: the command palette actions must run real operations
 * instead of only emitting `action` and closing (App.vue never listened to it).
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import CommandPalette from '@/components/CommandPalette.vue'
import ToastNotifications from '@/components/ToastNotifications.vue'
import { useToast } from '@/composables/useToast'
import * as libraryApi from '@/api/library'
import * as queueApi from '@/api/queue'
import * as downloadEnqueue from '@/api/downloadEnqueue'

const push = vi.fn()

vi.mock('vue-router', () => ({
    useRouter: () => ({ push })
}))

vi.mock('@/api/library', () => ({
    searchTracks: vi.fn(),
    getFavoriteTracks: vi.fn(),
}))

vi.mock('@/api/downloadEnqueue', () => ({
    enqueueDownloads: vi.fn(),
    enqueueRefusal: vi.fn(() => null),
}))

vi.mock('@/api/queue', () => ({
    clearQueue: vi.fn(),
    retryAllFailed: vi.fn()
}))

async function openPaletteWith(query: string) {
    const host = mount(ToastNotifications, { attachTo: document.body })
    const wrapper = mount(CommandPalette, { attachTo: document.body })
    wrapper.vm.open()
    await flushPromises()

    const input = document.body.querySelector('.palette-input input') as HTMLInputElement
    input.value = query
    input.dispatchEvent(new Event('input'))
    await vi.advanceTimersByTimeAsync(250)
    await flushPromises()
    return { wrapper, host }
}

function clickAction() {
    const action = document.body.querySelector('.result-action') as HTMLElement
    expect(action).not.toBeNull()
    action.click()
}

describe('CommandPalette — actions run real operations (audit 2)', () => {
    beforeEach(() => {
        vi.useFakeTimers({ shouldAdvanceTime: true })
        const { toasts, dismiss } = useToast()
        toasts.value.forEach((t) => dismiss(t.id))
        useToast().clearAllHistory()
        vi.mocked(libraryApi.searchTracks).mockResolvedValue({
            tracks: [], total: 0, offset: 0, limit: 10, has_more: false
        } as any)
    })

    afterEach(async () => {
        await vi.advanceTimersByTimeAsync(500)
        vi.useRealTimers()
        vi.clearAllMocks()
        document.body.innerHTML = ''
    })

    it('collects every favorite page before queueing downloads', async () => {
        vi.mocked(libraryApi.getFavoriteTracks)
            .mockResolvedValueOnce({
                tracks: [{ id: 1 }, { id: 2 }], total: 3, offset: 0, limit: 200, has_more: true
            } as any)
            .mockResolvedValueOnce({
                tracks: [{ id: 3 }], total: 3, offset: 2, limit: 200, has_more: false
            } as any)
        vi.mocked(downloadEnqueue.enqueueDownloads).mockResolvedValue({ enqueued: 3 } as any)

        const { wrapper, host } = await openPaletteWith('Download all favorites')
        clickAction()
        await vi.advanceTimersByTimeAsync(10)
        await flushPromises()

        expect(libraryApi.getFavoriteTracks).toHaveBeenCalledTimes(2)
        expect(downloadEnqueue.enqueueDownloads).toHaveBeenCalledWith({
            target: 'tracks',
            trackIds: [1, 2, 3],
            priority: 50,
            allowFallback: true,
        })
        expect(useToast().toasts.value.some(t => t.type === 'success')).toBe(true)

        wrapper.unmount()
        host.unmount()
    })

    it('asks for confirmation in-app before clearing the download queue', async () => {
        vi.mocked(queueApi.clearQueue).mockResolvedValue(7 as any)

        const { wrapper, host } = await openPaletteWith('Clear download queue')
        clickAction()
        await vi.advanceTimersByTimeAsync(10)
        await flushPromises()

        expect(queueApi.clearQueue).not.toHaveBeenCalled()
        const dialog = document.body.querySelector('[role="alertdialog"]')
        expect(dialog).not.toBeNull()

        // Cancel first: nothing must happen.
        ;(document.body.querySelector('.dialog-cancel') as HTMLElement).click()
        await vi.advanceTimersByTimeAsync(10)
        await flushPromises()
        expect(queueApi.clearQueue).not.toHaveBeenCalled()

        wrapper.unmount()
        host.unmount()
    })

    it('surfaces a backend failure as an error toast instead of doing nothing', async () => {
        vi.mocked(queueApi.retryAllFailed).mockRejectedValue(new Error('worker offline'))

        const { wrapper, host } = await openPaletteWith('Retry failed downloads')
        clickAction()
        await vi.advanceTimersByTimeAsync(10)
        await flushPromises()

        const toasts = useToast().toasts.value
        expect(toasts[0].type).toBe('error')
        expect(toasts[0].description).toContain('worker offline')

        wrapper.unmount()
        host.unmount()
    })
})
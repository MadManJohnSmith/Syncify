/**
 * X-32 (controls and dialogs keep their keys) and X-67 (registry: one combo,
 * several owners; Cmd as Ctrl; number row on AZERTY).
 */
import { describe, it, expect, afterEach, vi } from 'vitest'
import {
    registerPlaybackShortcuts,
    registerShortcut,
    type PlaybackShortcutActions,
} from '@/composables/useKeyboardShortcuts'

function actions(): PlaybackShortcutActions {
    return {
        toggle: vi.fn(), seekBy: vi.fn(), next: vi.fn(), previous: vi.fn(),
        changeVolume: vi.fn(), toggleMute: vi.fn(), toggleShuffle: vi.fn(), cycleRepeat: vi.fn(),
    }
}

function press(target: EventTarget, init: KeyboardEventInit): KeyboardEvent {
    const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
    target.dispatchEvent(event)
    return event
}

const cleanups: Array<() => void> = []

afterEach(() => {
    cleanups.splice(0).forEach(cleanup => cleanup())
    document.body.innerHTML = ''
})

function element(html: string): HTMLElement {
    document.body.innerHTML = html
    return document.body.firstElementChild as HTMLElement
}

describe('X-32 — playback keys and focused controls', () => {
    it.each([
        '<button></button>',
        '<a href="#"></a>',
        '<div role="switch" tabindex="0"></div>',
        '<div role="menuitem" tabindex="0"></div>',
        '<div role="slider" tabindex="0"></div>',
    ])('leaves Space and arrows to %s', (html) => {
        const player = actions()
        cleanups.push(registerPlaybackShortcuts(player))
        const target = element(html)
        const onWindow = vi.fn()
        window.addEventListener('keydown', onWindow)
        cleanups.push(() => window.removeEventListener('keydown', onWindow))

        const space = press(target, { key: ' ' })
        const arrow = press(target, { key: 'ArrowRight' })

        expect(space.defaultPrevented).toBe(false)
        expect(arrow.defaultPrevented).toBe(false)
        expect(player.toggle).not.toHaveBeenCalled()
        expect(player.seekBy).not.toHaveBeenCalled()
        // Space does not reach window listeners (Library's play/pause).
        expect(onWindow).toHaveBeenCalledTimes(1)
    })

    it('still plays and pauses from a focused list or page', () => {
        const player = actions()
        cleanups.push(registerPlaybackShortcuts(player))
        press(element('<div tabindex="0"></div>'), { key: ' ' })
        expect(player.toggle).toHaveBeenCalledOnce()
    })

    it('does nothing while a modal dialog is open', () => {
        const player = actions()
        cleanups.push(registerPlaybackShortcuts(player))
        element('<div role="dialog" aria-modal="true"></div>')
        press(document.body, { key: 'm' })
        press(document.body, { key: ' ' })
        expect(player.toggleMute).not.toHaveBeenCalled()
        expect(player.toggle).not.toHaveBeenCalled()
    })
})

describe('X-67 — registry', () => {
    it('gives a combo back to the previous owner when the newer one leaves or declines', () => {
        const first = vi.fn()
        const second = vi.fn()
        const declining = vi.fn()
        cleanups.push(registerShortcut('Escape', first))
        const removeSecond = registerShortcut('Escape', second)
        cleanups.push(registerShortcut('Escape', declining, { when: () => false }))

        press(document.body, { key: 'Escape' })
        expect(second).toHaveBeenCalledOnce()
        expect(first).not.toHaveBeenCalled()

        removeSecond()
        press(document.body, { key: 'Escape' })
        expect(first).toHaveBeenCalledOnce()
        expect(declining).not.toHaveBeenCalled()
    })

    it('accepts Cmd where the combo says Ctrl', () => {
        const handler = vi.fn()
        cleanups.push(registerShortcut('Ctrl+,', handler))
        press(document.body, { key: ',', metaKey: true })
        expect(handler).toHaveBeenCalledOnce()
    })

    it('matches a number shortcut by physical key on AZERTY', () => {
        const handler = vi.fn()
        cleanups.push(registerShortcut('Ctrl+1', handler))
        press(document.body, { key: '&', code: 'Digit1', ctrlKey: true })
        expect(handler).toHaveBeenCalledOnce()
    })
})

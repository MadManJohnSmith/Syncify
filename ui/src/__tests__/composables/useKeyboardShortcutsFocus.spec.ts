/**
 * X-32 (controls and dialogs keep their keys) and X-67 (registry: one combo,
 * several owners; Cmd as Ctrl; number row on AZERTY).
 */
import { describe, it, expect, afterEach, vi } from 'vitest'
import {
    SINGLE_KEY_SHORTCUTS_STORAGE_KEY,
    isSingleCharacterShortcut,
    registerPlaybackShortcuts,
    registerShortcut,
    resetSingleKeyShortcutsForTests,
    setSingleKeyShortcutsEnabled,
    singleKeyShortcutsEnabled,
    syncSingleKeyShortcutsFromBackend,
    type PlaybackShortcutActions,
} from '@/composables/useKeyboardShortcuts'
import { mockInvoke, resetMocks } from '../setup'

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
    resetSingleKeyShortcutsForTests()
    resetMocks()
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

describe('WCAG 2.2 SC 2.1.4 — single-key shortcuts toggle and control guard', () => {
    it.each([
        ['M', true],
        ['S', true],
        ['R', true],
        ['?', true],
        ['Shift+?', true],
        ['D', true],
        ['Q', true],
        ['N', true],
        ['F', true],
        ['V', true],
        ['1', true],
        ['+', true],
        ['Ctrl+K', false],
        ['Ctrl+/', false],
        ['Ctrl+H', false],
        ['Ctrl+F', false],
        ['Ctrl+1', false],
        ['Ctrl+ArrowLeft', false],
        ['Alt+M', false],
        ['Meta+K', false],
        ['Space', false],
        [' ', false],
        ['Escape', false],
        ['Enter', false],
        ['Delete', false],
        ['Backspace', false],
        ['ArrowLeft', false],
        ['ArrowRight', false],
        ['↑', false],
    ])('isSingleCharacterShortcut(%s) === %s', (keys, expected) => {
        expect(isSingleCharacterShortcut(keys)).toBe(expected)
    })

    it('disables M, S, R, and ? when singleKeyShortcutsEnabled is false while keeping modifier and non-character keys active', () => {
        const player = actions()
        const onHelp = vi.fn()
        const onCtrlSlash = vi.fn()
        const onCtrlK = vi.fn()
        const onCtrl1 = vi.fn()
        const onEscape = vi.fn()
        cleanups.push(
            registerPlaybackShortcuts(player),
            registerShortcut('?', onHelp, { ignoreOnControls: true }),
            registerShortcut('Ctrl+/', onCtrlSlash),
            registerShortcut('Ctrl+K', onCtrlK),
            registerShortcut('Ctrl+1', onCtrl1),
            registerShortcut('Escape', onEscape),
        )

        setSingleKeyShortcutsEnabled(false)

        expect(press(document.body, { key: 'm' }).defaultPrevented).toBe(false)
        expect(press(document.body, { key: 's' }).defaultPrevented).toBe(false)
        expect(press(document.body, { key: 'r' }).defaultPrevented).toBe(false)
        expect(press(document.body, { key: '?', shiftKey: true }).defaultPrevented).toBe(false)
        expect(player.toggleMute).not.toHaveBeenCalled()
        expect(player.toggleShuffle).not.toHaveBeenCalled()
        expect(player.cycleRepeat).not.toHaveBeenCalled()
        expect(onHelp).not.toHaveBeenCalled()

        // Non-character and modifier shortcuts still fire
        press(document.body, { key: ' ' })
        press(document.body, { key: 'ArrowRight' })
        press(document.body, { key: 'ArrowLeft', ctrlKey: true })
        press(document.body, { key: '/', ctrlKey: true })
        press(document.body, { key: 'k', ctrlKey: true })
        press(document.body, { key: '1', ctrlKey: true })
        press(document.body, { key: 'Escape' })

        expect(player.toggle).toHaveBeenCalledOnce()
        expect(player.seekBy).toHaveBeenCalledOnce()
        expect(player.previous).toHaveBeenCalledOnce()
        expect(onCtrlSlash).toHaveBeenCalledOnce()
        expect(onCtrlK).toHaveBeenCalledOnce()
        expect(onCtrl1).toHaveBeenCalledOnce()
        expect(onEscape).toHaveBeenCalledOnce()
    })

    it.each([
        '<button>Action</button>',
        '<a href="#">Link</a>',
        '<div role="switch" tabindex="0"></div>',
        '<div role="tab" tabindex="0"></div>',
        '<div role="menuitem" tabindex="0"></div>',
    ])('does not fire M, S, R when focus is on %s even when enabled', (html) => {
        const player = actions()
        cleanups.push(registerPlaybackShortcuts(player))
        const target = element(html)

        press(target, { key: 'm' })
        press(target, { key: 's' })
        press(target, { key: 'r' })

        expect(player.toggleMute).not.toHaveBeenCalled()
        expect(player.toggleShuffle).not.toHaveBeenCalled()
        expect(player.cycleRepeat).not.toHaveBeenCalled()
    })

    it('persists toggle state to localStorage and backend KV and hydrates cleanly', async () => {
        const saved: Array<{ key: string; value: string }> = []
        mockInvoke((cmd, args) => {
            if (cmd === 'save_setting') {
                saved.push(args as { key: string; value: string })
                return null
            }
            if (cmd === 'get_kv_settings') {
                return { [SINGLE_KEY_SHORTCUTS_STORAGE_KEY]: 'false' }
            }
            return null
        })

        setSingleKeyShortcutsEnabled(false)
        expect(singleKeyShortcutsEnabled.value).toBe(false)
        expect(localStorage.getItem(SINGLE_KEY_SHORTCUTS_STORAGE_KEY)).toBe('false')
        await Promise.resolve()
        expect(saved).toContainEqual({ key: SINGLE_KEY_SHORTCUTS_STORAGE_KEY, value: 'false' })

        resetSingleKeyShortcutsForTests(true)
        expect(singleKeyShortcutsEnabled.value).toBe(true)

        const synced = await syncSingleKeyShortcutsFromBackend()
        expect(synced).toBe(true)
        expect(singleKeyShortcutsEnabled.value).toBe(false)
        expect(localStorage.getItem(SINGLE_KEY_SHORTCUTS_STORAGE_KEY)).toBe('false')

        // Backend failure falls back cleanly
        mockInvoke((cmd) => {
            if (cmd === 'get_kv_settings') throw new Error('backend unavailable')
            return null
        })
        expect(await syncSingleKeyShortcutsFromBackend()).toBe(false)
    })
})

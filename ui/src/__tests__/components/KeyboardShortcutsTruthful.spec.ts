/**
 * Audit 8 regression: the cheat sheet used to advertise ~30 combinations that
 * had no handler anywhere in the app (Undo, Play/Pause, Ctrl+A/D/Q/N, Delete,
 * L, P, R, Ctrl+S/E/B/L, ...). The sheet is now derived from the bindings that
 * are actually registered, so a row without a handler is a test failure.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import KeyboardShortcuts from '@/components/KeyboardShortcuts.vue'
import {
    getRegisteredShortcuts,
    registerPlaybackShortcuts,
    formatKeys,
    openShortcutsHelp,
    closeShortcutsHelp,
    resetSingleKeyShortcutsForTests,
    singleKeyShortcutsEnabled,
    showShortcutsHelp,
} from '@/composables/useKeyboardShortcuts'

// Listed here but handled by their owner, outside the registry: Ctrl+K and
// Ctrl+F (App.vue), the track keys (LibraryView) and Ctrl+S (LyricsView).
const HANDLED_ELSEWHERE = ['Ctrl+K', 'Ctrl+F', 'D', 'Q', 'N', 'F', 'V', 'Ctrl+S']

function buildRouter() {
    return createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/', component: { template: '<div/>' } },
            { path: '/library', component: { template: '<div/>' } },
            { path: '/downloads', component: { template: '<div/>' } },
            { path: '/metadata', component: { template: '<div/>' } },
            { path: '/lyrics', component: { template: '<div/>' } },
            { path: '/accounts', component: { template: '<div/>' } },
            { path: '/migration', component: { template: '<div/>' } },
            { path: '/queue', component: { template: '<div/>' } },
            { path: '/settings', component: { template: '<div/>' } },
        ]
    })
}

function listedCombos(): string[] {
    return Array.from(document.querySelectorAll('.shortcut-row')).map(row => {
        const keys = Array.from(row.querySelectorAll('kbd')).map(k => k.textContent?.trim() || '')
        return keys.join('+')
    })
}

describe('KeyboardShortcuts — la hoja solo anuncia atajos que existen', () => {
    let router: ReturnType<typeof buildRouter>

    beforeEach(() => {
        closeShortcutsHelp()
        router = buildRouter()
        document.body.innerHTML = ''
    })

    afterEach(() => {
        closeShortcutsHelp()
        resetSingleKeyShortcutsForTests()
        document.body.innerHTML = ''
        vi.clearAllMocks()
    })

    it('every row in the sheet maps to a registered binding', async () => {
        const wrapper = mount(KeyboardShortcuts, {
            attachTo: document.body,
            global: { plugins: [router] }
        })
        await flushPromises()

        const noop = () => {}
        const stopPlayback = registerPlaybackShortcuts({
            toggle: noop, seekBy: noop, next: noop, previous: noop,
            changeVolume: noop, toggleMute: noop, toggleShuffle: noop, cycleRepeat: noop,
        })
        openShortcutsHelp()
        await flushPromises()

        const registered = new Set(getRegisteredShortcuts().map(s => formatKeys(s.keys).join('+')))
        const listed = listedCombos()

        // X-33: what the app handles is in the sheet.
        for (const combo of [...registered, ...HANDLED_ELSEWHERE.map(k => formatKeys(k).join('+'))]) {
            if (combo === 'Esc') continue
            expect(listed, `"${combo}" is handled but missing from the sheet`).toContain(combo)
        }

        expect(listed.length).toBeGreaterThan(0)
        for (const combo of listed) {
            const live = registered.has(combo) || HANDLED_ELSEWHERE.includes(combo) || combo === 'Escape'
            expect(live, `"${combo}" appears in the sheet but nothing handles it`).toBe(true)
        }

        stopPlayback()
        wrapper.unmount()
    })

    it('toggles single-key shortcuts from the modal, dims single-key rows, and keeps Ctrl+/ working', async () => {
        const wrapper = mount(KeyboardShortcuts, {
            attachTo: document.body,
            global: { plugins: [router] }
        })
        await flushPromises()

        openShortcutsHelp()
        await flushPromises()

        const toggle = document.querySelector('[data-testid="modal-single-key-shortcuts-toggle"]') as HTMLButtonElement | null
        expect(toggle).not.toBeNull()
        expect(toggle?.getAttribute('role')).toBe('switch')
        expect(toggle?.getAttribute('aria-checked')).toBe('true')
        expect(document.querySelectorAll('[data-shortcut-disabled="true"]').length).toBe(0)

        toggle!.click()
        await flushPromises()

        expect(singleKeyShortcutsEnabled.value).toBe(false)
        expect(toggle?.getAttribute('aria-checked')).toBe('false')
        expect(document.querySelector('[data-testid="single-key-disabled-notice"]')).not.toBeNull()

        const disabledCombos = Array.from(document.querySelectorAll('[data-shortcut-disabled="true"]')).map(row =>
            Array.from(row.querySelectorAll('kbd')).map(k => k.textContent?.trim() || '').join('+')
        )
        expect(disabledCombos).toEqual(expect.arrayContaining(['?', 'D', 'Q', 'N', 'F', 'V']))
        expect(disabledCombos).not.toContain('Ctrl+/')
        expect(disabledCombos).not.toContain('Space')
        expect(disabledCombos).not.toContain('Escape')

        // Closing the modal: '?' must not re-open it while disabled, but Ctrl+/ still does
        closeShortcutsHelp()
        await flushPromises()
        document.body.dispatchEvent(new KeyboardEvent('keydown', { key: '?', shiftKey: true, bubbles: true, cancelable: true }))
        await flushPromises()
        expect(showShortcutsHelp.value).toBe(false)

        document.body.dispatchEvent(new KeyboardEvent('keydown', { key: '/', ctrlKey: true, bubbles: true, cancelable: true }))
        await flushPromises()
        expect(showShortcutsHelp.value).toBe(true)

        wrapper.unmount()
    })

    it('does not open shortcuts help on ? when focus is on an interactive control', async () => {
        const wrapper = mount(KeyboardShortcuts, {
            attachTo: document.body,
            global: { plugins: [router] }
        })
        await flushPromises()

        const button = document.createElement('button')
        document.body.appendChild(button)
        button.dispatchEvent(new KeyboardEvent('keydown', { key: '?', shiftKey: true, bubbles: true, cancelable: true }))
        await flushPromises()
        expect(showShortcutsHelp.value).toBe(false)

        wrapper.unmount()
    })

})
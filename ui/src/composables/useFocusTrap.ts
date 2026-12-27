import { nextTick, onBeforeUnmount, toValue, watch, type MaybeRefOrGetter, type Ref } from 'vue'

const FOCUSABLE = [
    'a[href]',
    'button:not([disabled])',
    'input:not([disabled]):not([type="hidden"])',
    'select:not([disabled])',
    'textarea:not([disabled])',
    '[tabindex]:not([tabindex="-1"])',
].join(',')

function focusables(root: HTMLElement): HTMLElement[] {
    return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE))
        .filter((el) => !el.hasAttribute('inert') && el.getAttribute('aria-hidden') !== 'true')
        // Tab order is document order; some DOM engines group a comma
        // selector's matches by selector instead.
        .sort((a, b) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1))
}

/** Open traps, newest last: only the newest one handles Tab, so a dialog
 *  opened from inside a modal keeps focus without the modal pulling it back. */
const openTraps: symbol[] = []

/** Reference count for `#app[inert]` across teleported modals so nested modals
 *  keep the background inert until the last teleported modal closes. */
let inertAppCount = 0

export interface UseFocusTrapOptions {
    /** Trap Tab / Shift+Tab inside `container`. Set false for custom Tab handling. */
    trapTab?: MaybeRefOrGetter<boolean>
    /** Optional initial focus target when the dialog opens. */
    initialFocus?: MaybeRefOrGetter<HTMLElement | null>
    /** Mark `#app` inert while open if `container` lives outside `#app` (default: true). */
    inertApp?: boolean
}

/**
 * Keeps Tab inside `container` while `active` is true, marks `#app` inert for
 * teleported dialogs (reference-counted across nested modals), moves focus in
 * when it opens and gives it back to whatever had it before when it closes.
 * Every modal, the command palette and the full-screen player share this one.
 */
export function useFocusTrap(
    container: Ref<HTMLElement | null>,
    active: Ref<boolean>,
    options: UseFocusTrapOptions = {},
) {
    let previous: HTMLElement | null = null
    let started = false
    let inertClaimed = false
    const id = Symbol('focus-trap')

    function claimInert(root: HTMLElement | null) {
        if (options.inertApp === false || inertClaimed || !root) return
        const appRoot = document.getElementById('app')
        if (!appRoot || appRoot.contains(root)) return
        inertClaimed = true
        if (inertAppCount === 0) appRoot.setAttribute('inert', '')
        inertAppCount += 1
    }

    function releaseInert() {
        if (!inertClaimed) return
        inertClaimed = false
        inertAppCount = Math.max(0, inertAppCount - 1)
        if (inertAppCount === 0) {
            document.getElementById('app')?.removeAttribute('inert')
        }
    }

    function onKeydown(event: KeyboardEvent) {
        if (event.key !== 'Tab' || !container.value) return
        if (options.trapTab !== undefined && !toValue(options.trapTab)) return
        if (openTraps[openTraps.length - 1] !== id) return
        const items = focusables(container.value)
        if (items.length === 0) {
            event.preventDefault()
            container.value.focus()
            return
        }
        const first = items[0]
        const last = items[items.length - 1]
        const current = document.activeElement
        if (event.shiftKey && (current === first || !container.value.contains(current))) {
            event.preventDefault()
            last.focus()
        } else if (!event.shiftKey && (current === last || !container.value.contains(current))) {
            event.preventDefault()
            first.focus()
        }
    }

    function start() {
        if (started) return
        started = true
        previous = document.activeElement instanceof HTMLElement ? document.activeElement : null
        openTraps.push(id)
        document.addEventListener('keydown', onKeydown, true)
        claimInert(container.value)
        void nextTick(() => {
            if (!started) return
            const root = container.value
            if (!root) return
            claimInert(root)
            const initial = options.initialFocus ? toValue(options.initialFocus) : null
            const preferred = initial && root.contains(initial)
                ? initial
                : root.querySelector<HTMLElement>('[data-autofocus]')
            ;(preferred ?? focusables(root)[0] ?? root).focus()
        })
    }

    function stop() {
        if (!started) return
        started = false
        document.removeEventListener('keydown', onKeydown, true)
        const index = openTraps.indexOf(id)
        if (index !== -1) openTraps.splice(index, 1)
        // Release `#app` inert before restoring focus so the trigger inside
        // `#app` can receive focus in real browsers.
        releaseInert()
        if (previous && document.contains(previous)) previous.focus()
        previous = null
    }

    watch(active, (on, was) => {
        if (on && !was) start()
        else if (!on && was) stop()
    }, { immediate: true })

    onBeforeUnmount(() => { if (started) stop() })
}

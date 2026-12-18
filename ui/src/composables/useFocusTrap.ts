import { nextTick, onBeforeUnmount, watch, type Ref } from 'vue'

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

/**
 * Keeps Tab inside `container` while `active` is true, moves focus in when it
 * opens and gives it back to whatever had it before when it closes. Every
 * modal, the command palette and the full-screen player share this one.
 */
export function useFocusTrap(container: Ref<HTMLElement | null>, active: Ref<boolean>) {
    let previous: HTMLElement | null = null
    const id = Symbol('focus-trap')

    function onKeydown(event: KeyboardEvent) {
        if (event.key !== 'Tab' || !container.value) return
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
        previous = document.activeElement instanceof HTMLElement ? document.activeElement : null
        openTraps.push(id)
        document.addEventListener('keydown', onKeydown, true)
        void nextTick(() => {
            const root = container.value
            if (!root) return
            const preferred = root.querySelector<HTMLElement>('[data-autofocus]')
            ;(preferred ?? focusables(root)[0] ?? root).focus()
        })
    }

    function stop() {
        document.removeEventListener('keydown', onKeydown, true)
        const index = openTraps.indexOf(id)
        if (index !== -1) openTraps.splice(index, 1)
        if (previous && document.contains(previous)) previous.focus()
        previous = null
    }

    watch(active, (on, was) => {
        if (on && !was) start()
        else if (!on && was) stop()
    }, { immediate: true })

    onBeforeUnmount(() => { if (active.value) stop() })
}

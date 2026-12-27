import { ref, onMounted, onUnmounted, getCurrentInstance, type Ref } from 'vue'

export type ShortcutHandler = (event: KeyboardEvent) => void

export interface ShortcutBinding {
    /** Set by the registry: identifies this registration when removing it. */
    id?: number
    keys: string
    handler: ShortcutHandler
    description?: string
    category?: string
    when?: () => boolean
    /**
     * Never dispatch while the focus is in a text field, not even for Ctrl
     * combinations. Playback shortcuts set it: inside a field Ctrl+Arrow is
     * word navigation, not prev/next.
     */
    ignoreWhenTyping?: boolean
    /** X-32: never dispatch while the focus is on a control that owns the key. */
    ignoreOnControls?: boolean
}

export interface ShortcutOptions {
    description?: string
    category?: string
    global?: boolean
    when?: () => boolean
    ignoreWhenTyping?: boolean
    ignoreOnControls?: boolean
}

// Parse key combo string like "Ctrl+K" or "Shift+Enter"
export function parseKeys(keys: string): { ctrl: boolean; shift: boolean; alt: boolean; meta: boolean; key: string } {
    const parts = keys.toLowerCase().split('+').map(p => p.trim())
    return {
        ctrl: parts.includes('ctrl') || parts.includes('control'),
        shift: parts.includes('shift'),
        alt: parts.includes('alt'),
        meta: parts.includes('meta') || parts.includes('cmd') || parts.includes('command'),
        key: parts.filter(p => !['ctrl', 'control', 'shift', 'alt', 'meta', 'cmd', 'command'].includes(p))[0] || ''
    }
}

// Check if event matches key combo
export function matchesKeys(event: KeyboardEvent, keys: string): boolean {
    const parsed = parseKeys(keys)

    // X-67: Cmd stands for Ctrl in a "Ctrl+…" combo. Not with arrows: Cmd+Arrow
    // belongs to the system and to text navigation.
    const cmdAsCtrl = parsed.ctrl && !parsed.meta && !parsed.key.startsWith('arrow')
    if ((event.ctrlKey || (cmdAsCtrl && event.metaKey)) !== parsed.ctrl) return false
    if (event.altKey !== parsed.alt) return false
    if (!cmdAsCtrl && event.metaKey !== parsed.meta) return false

    // Normalize key names
    const eventKey = event.key.toLowerCase()
    const targetKey = parsed.key.toLowerCase()

    // Handle shift key requirement:
    // If target key is a shifted symbol like '?' (which naturally requires Shift on most keyboards)
    // and shift wasn't explicitly demanded in the shortcut string (e.g. "?" instead of "Shift+?"),
    // allow event.shiftKey to be true when event.key matches targetKey.
    const isShiftedSymbol = parsed.key === '?' || (parsed.key.length === 1 && !/[a-z0-9]/i.test(parsed.key))
    if (!parsed.shift && event.shiftKey && !isShiftedSymbol) return false
    if (parsed.shift && !event.shiftKey) return false

    // X-67: on AZERTY the number row types symbols; the physical key still counts.
    if (/^[0-9]$/.test(targetKey) && event.code === `Digit${targetKey}`) return true

    // Handle special keys
    const keyMap: Record<string, string[]> = {
        'escape': ['escape', 'esc'],
        'enter': ['enter', 'return'],
        'space': [' ', 'space', 'spacebar'],
        'arrowup': ['arrowup', '↑', 'up'],
        'arrowdown': ['arrowdown', '↓', 'down'],
        'arrowleft': ['arrowleft', '←', 'left'],
        'arrowright': ['arrowright', '→', 'right'],
        'delete': ['delete', 'del'],
        'backspace': ['backspace'],
    }

    for (const [standard, aliases] of Object.entries(keyMap)) {
        if (aliases.includes(targetKey) && eventKey === standard) return true
        if (aliases.includes(eventKey) && targetKey === standard) return true
    }

    return eventKey === targetKey
}

// Global shortcut registry. X-67: a combo keeps every binding registered for
// it; the newest one whose `when` passes wins, and removing it gives the combo
// back to the previous owner.
type BindingRegistry = Map<string, ShortcutBinding[]>

const globalBindings = ref<BindingRegistry>(new Map())

let nextBindingId = 0

function addBinding(registry: BindingRegistry, binding: ShortcutBinding): () => void {
    const stack = registry.get(binding.keys) ?? []
    const id = ++nextBindingId
    stack.push({ ...binding, id })
    registry.set(binding.keys, stack)
    return () => {
        const current = registry.get(binding.keys)
        if (!current) return
        // By id: two registrations may share one handler function.
        const index = current.findIndex(b => b.id === id)
        if (index !== -1) current.splice(index, 1)
        if (current.length === 0) registry.delete(binding.keys)
    }
}

function activeBindings(registry: BindingRegistry): ShortcutBinding[] {
    return Array.from(registry.values(), stack => stack[stack.length - 1])
}

// Shared reactive state for shortcuts help modal
export const showShortcutsHelp: Ref<boolean> = ref(false)

export function openShortcutsHelp(): void {
    showShortcutsHelp.value = true
}

export function closeShortcutsHelp(): void {
    showShortcutsHelp.value = false
}

export function toggleShortcutsHelp(): void {
    showShortcutsHelp.value = !showShortcutsHelp.value
}

// Global standalone shortcut registration
export function registerShortcut(
    keys: string,
    handler: ShortcutHandler,
    options?: ShortcutOptions
): () => void {
    const binding: ShortcutBinding = {
        keys,
        handler,
        description: options?.description,
        category: options?.category,
        when: options?.when,
        ignoreWhenTyping: options?.ignoreWhenTyping,
        ignoreOnControls: options?.ignoreOnControls
    }
    return addBinding(globalBindings.value, binding)
}

// Global getter for registered shortcuts
export function getRegisteredShortcuts(): ShortcutBinding[] {
    return activeBindings(globalBindings.value)
}

/**
 * True when the event goes to something the user is typing in. `<select>` is
 * included: arrows change its value. `isContentEditable` is not implemented
 * by every engine (jsdom among them), so the attribute of the ancestors is
 * checked too.
 */
export function isTypingTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false
    if (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT') {
        return true
    }
    if (target.isContentEditable) return true
    return target.closest('[contenteditable]:not([contenteditable="false"])') !== null
}

const CONTROL_SELECTOR = [
    'button', 'a[href]', 'input', 'textarea', 'select', 'summary',
    '[role="button"]', '[role="link"]', '[role="switch"]', '[role="checkbox"]',
    '[role="radio"]', '[role="tab"]', '[role="slider"]', '[role="combobox"]',
    '[role="spinbutton"]', '[role="option"]', '[role="listbox"]', '[role="menu"]',
    '[role="menuitem"]', '[role="menuitemradio"]', '[role="menuitemcheckbox"]',
].join(',')

/** X-32: true when the focused element uses Space and arrows itself. */
export function isInteractiveTarget(target: EventTarget | null): boolean {
    return target instanceof Element && target.closest(CONTROL_SELECTOR) !== null
}

/**
 * Searches `bindings` for the first combo that matches the event and runs it.
 * Returns whether it fired anything.
 */
function dispatchBinding(
    event: KeyboardEvent,
    bindings: BindingRegistry
): boolean {
    if (event.defaultPrevented) return false

    const typing = isTypingTarget(event.target)

    for (const [keys, stack] of bindings) {
        if (!matchesKeys(event, keys)) continue
        const binding = [...stack].reverse().find(b => !b.when || b.when())
        if (!binding) continue
        if (binding.ignoreOnControls && isInteractiveTarget(event.target)) {
            // The control keeps its key. For Space, window listeners (Library's
            // play/pause) must not take it either.
            if (!typing && event.key === ' ') event.stopPropagation()
            continue
        }
        if (typing) {
            // Legacy behaviour: Ctrl and Escape still reach bindings from a
            // field (Ctrl+K, Escape to close). `ignoreWhenTyping` opts out.
            const allowedInTextField = !binding.ignoreWhenTyping
                && (keys.toLowerCase().includes('ctrl') || keys.toLowerCase().includes('escape'))
            if (!allowedInTextField) continue
        }

        event.preventDefault()
        binding.handler(event)
        return true
    }
    return false
}

function handleGlobalKeydown(event: KeyboardEvent) {
    dispatchBinding(event, globalBindings.value)
}

// A single global listener for the whole registry: useShortcut() and
// registerShortcut() work without each component adding its own.
if (typeof document !== 'undefined') {
    document.addEventListener('keydown', handleGlobalKeydown)
}

// Format keys utility
export function formatKeys(keys: string): string[] {
    return keys.split('+').map(k => {
        const key = k.trim()
        const displayMap: Record<string, string> = {
            'ctrl': 'Ctrl',
            'control': 'Ctrl',
            'shift': 'Shift',
            'alt': 'Alt',
            'meta': '⌘',
            'cmd': '⌘',
            'command': '⌘',
            'escape': 'Esc',
            'enter': 'Enter',
            'space': 'Space',
            'arrowup': '↑',
            'arrowdown': '↓',
            'arrowleft': '←',
            'arrowright': '→',
            'delete': 'Del',
            'backspace': '⌫',
        }
        return displayMap[key.toLowerCase()] || key.charAt(0).toUpperCase() + key.slice(1)
    })
}

export function useKeyboardShortcuts() {
    const localBindings = ref<BindingRegistry>(new Map())

    // Register a shortcut (supports local and global)
    function register(
        keys: string,
        handler: ShortcutHandler,
        options?: ShortcutOptions
    ): () => void {
        const binding: ShortcutBinding = {
            keys,
            handler,
            description: options?.description,
            category: options?.category,
            when: options?.when,
            ignoreWhenTyping: options?.ignoreWhenTyping,
            ignoreOnControls: options?.ignoreOnControls
        }

        return addBinding(options?.global ? globalBindings.value : localBindings.value, binding)
    }

    // Alias for register to fulfill registerShortcut(...)
    const registerShortcutFn = register

    // Unregister a shortcut
    function unregister(keys: string, global?: boolean): void {
        if (global) {
            globalBindings.value.delete(keys)
        } else {
            localBindings.value.delete(keys)
        }
    }

    // Get registered shortcuts (both local and global)
    function getRegisteredShortcutsFn(): ShortcutBinding[] {
        const map = new Map<string, ShortcutBinding>()
        for (const binding of activeBindings(globalBindings.value)) {
            map.set(binding.keys, binding)
        }
        for (const binding of activeBindings(localBindings.value)) {
            map.set(binding.keys, binding)
        }
        return Array.from(map.values())
    }

    // Handle keydown event. Only the local bindings of this instance: global
// ones are handled by the module's single listener, and dispatchBinding would
// run again if checked here (preventDefault() does not mark the event when it
// is not cancelable, which is how tests dispatch it).
    function handleKeydown(event: KeyboardEvent) {
        dispatchBinding(event, localBindings.value)
    }

    const cleanup = () => {
        if (typeof document !== 'undefined') {
            document.removeEventListener('keydown', handleKeydown)
        }
        localBindings.value.clear()
    }

    if (getCurrentInstance()) {
        onMounted(() => {
            document.addEventListener('keydown', handleKeydown)
        })

        onUnmounted(() => {
            cleanup()
        })
    }

    return {
        showShortcutsHelp,
        openShortcutsHelp,
        closeShortcutsHelp,
        toggleShortcutsHelp,
        register,
        registerShortcut: registerShortcutFn,
        unregister,
        getRegisteredShortcuts: getRegisteredShortcutsFn,
        formatKeys,
        handleKeydown,
        cleanup
    }
}

// Utility hook for single shortcut
export function useShortcut(
    keys: string,
    handler: ShortcutHandler,
    options?: ShortcutOptions
): () => void {
    // Register in the global map so a single document listener handles all
    // shortcuts. It used to create its own instance of
    // useKeyboardShortcuts() for each component that used it, and each one
    // added its own keyboard listener to `document`.
    const unregister = registerShortcut(keys, handler, {
        description: options?.description,
        category: options?.category,
        when: options?.when,
        ignoreWhenTyping: options?.ignoreWhenTyping,
        ignoreOnControls: options?.ignoreOnControls
    })

    if (getCurrentInstance()) {
        onUnmounted(unregister)
    }

    return unregister
}

// ---------------------------------------------------------------------------
// Playback shortcuts (P04, #135)
// ---------------------------------------------------------------------------

/**
 * Actions the playback shortcuts invoke. The app wires them to `usePlayer`,
 * whose mutations go through the backend queue commands; tests pass a
 * simulated queue instead.
 */
export interface PlaybackShortcutActions {
    toggle: () => void
    seekBy: (seconds: number) => void
    next: () => void
    previous: () => void
    changeVolume: (delta: number) => void
    toggleMute: () => void
    toggleShuffle: () => void
    cycleRepeat: () => void
}

/** Lateral arrow jump, in seconds. */
export const PLAYBACK_SEEK_STEP_SEC = 5
/** Vertical arrow step over the 0..1 volume scale. */
export const PLAYBACK_VOLUME_STEP = 0.05

/**
 * An open editor that owns the keyboard (the lyrics sync editor) marks itself
 * with this attribute; playback shortcuts stay out of its way until it closes.
 */
export const PLAYBACK_SHORTCUTS_BLOCK_SELECTOR = '[data-playback-shortcuts="off"]'

export function isPlaybackShortcutsBlocked(): boolean {
    // X-32: an open modal dialog owns the keyboard too, except the fullscreen
    // player itself (which carries data-playback-shortcuts="allow").
    return typeof document !== 'undefined'
        && document.querySelector(`${PLAYBACK_SHORTCUTS_BLOCK_SELECTOR}, [aria-modal="true"]:not([data-playback-shortcuts="allow"])`) !== null
}

interface PlaybackShortcutDef {
    keys: string
    description: string
    run: (actions: PlaybackShortcutActions) => void
    ignoreOnControls?: boolean
}

/**
 * Window playback shortcuts. None shares a combination with the existing
 * view bindings: the letter shortcuts of LibraryView are D, Q, N, F and V,
 * and Ctrl+R / Ctrl+/ / Ctrl+1..8 require Ctrl (only prev/next and volume do here).
 * Volume needs Ctrl so that a bare arrow (scrolling a list) never mutes the
 * player without notice (#735).
 */
const playbackShortcutDefs: readonly PlaybackShortcutDef[] = [
    { keys: 'Space', ignoreOnControls: true, description: 'Play / pause', run: actions => actions.toggle() },
    { keys: 'ArrowLeft', ignoreOnControls: true, description: 'Seek back 5 seconds', run: actions => actions.seekBy(-PLAYBACK_SEEK_STEP_SEC) },
    { keys: 'ArrowRight', ignoreOnControls: true, description: 'Seek forward 5 seconds', run: actions => actions.seekBy(PLAYBACK_SEEK_STEP_SEC) },
    { keys: 'Ctrl+ArrowLeft', description: 'Previous track', run: actions => actions.previous() },
    { keys: 'Ctrl+ArrowRight', description: 'Next track', run: actions => actions.next() },
    { keys: 'Ctrl+ArrowUp', description: 'Volume up', run: actions => actions.changeVolume(PLAYBACK_VOLUME_STEP) },
    { keys: 'Ctrl+ArrowDown', description: 'Volume down', run: actions => actions.changeVolume(-PLAYBACK_VOLUME_STEP) },
    { keys: 'M', description: 'Mute / unmute', run: actions => actions.toggleMute() },
    { keys: 'S', description: 'Toggle shuffle', run: actions => actions.toggleShuffle() },
    { keys: 'R', description: 'Cycle repeat mode', run: actions => actions.cycleRepeat() },
]

/** Combination and description of every playback shortcut, for the help sheet. */
export const PLAYBACK_SHORTCUTS: ReadonlyArray<{ keys: string; description: string }> = playbackShortcutDefs

/** Combinations published by the playback shortcuts (tests and help sheet). */
export const PLAYBACK_SHORTCUT_KEYS: readonly string[] = playbackShortcutDefs.map(def => def.keys)

/**
 * Registers the window playback shortcuts in the shared registry and returns
 * the function that removes them. It adds no listener of its own: the single
 * registry listener dispatches them.
 */
export function registerPlaybackShortcuts(actions: PlaybackShortcutActions): () => void {
    const unbinders = playbackShortcutDefs.map(def =>
        registerShortcut(def.keys, () => def.run(actions), {
            description: def.description,
            category: 'Playback',
            ignoreWhenTyping: true,
            ignoreOnControls: def.ignoreOnControls,
            when: () => !isPlaybackShortcutsBlocked()
        })
    )
    return () => unbinders.forEach(unbind => unbind())
}

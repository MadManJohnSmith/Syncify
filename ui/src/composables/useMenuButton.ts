import { computed, nextTick, onBeforeUnmount, ref, useId, type Ref } from 'vue'
import { useEscapeLayer } from '@/composables/useEscapeLayer'

export interface UseMenuButtonOptions {
  /** Optional deterministic ID prefix (defaults to Vue `useId()`). */
  idPrefix?: string
  /** Optional root container ref used to detect outside clicks. */
  rootRef?: Ref<HTMLElement | null>
  /** Optional callback invoked whenever the menu opens. */
  onOpen?: () => void
  /** Optional callback invoked whenever the menu closes. */
  onClose?: () => void
}

const MENU_ITEM_SELECTOR = '[role="menuitem"], [role="menuitemcheckbox"], [role="menuitemradio"]'

function isMenuItemEnabled(el: HTMLElement): boolean {
  if ((el as HTMLButtonElement).disabled) return false
  if (el.hasAttribute('disabled')) return false
  if (el.getAttribute('aria-disabled') === 'true') return false
  return true
}

/**
 * ARIA 1.2 menu button composable integrated with `useEscapeLayer`.
 * Moves focus to the first enabled menuitem on open, cycles enabled items
 * with ArrowDown/ArrowUp/Home/End, and restores focus to the trigger on close.
 */
export function useMenuButton(options: UseMenuButtonOptions = {}) {
  const prefix = options.idPrefix ?? useId()
  const menuId = `${prefix}-menu`

  const rootRef = options.rootRef ?? ref<HTMLElement | null>(null)
  const triggerRef = ref<HTMLElement | null>(null)
  const menuRef = ref<HTMLElement | null>(null)
  const isOpen = ref(false)

  function getEnabledItems(): HTMLElement[] {
    if (!menuRef.value) return []
    return Array.from(menuRef.value.querySelectorAll<HTMLElement>(MENU_ITEM_SELECTOR)).filter(
      isMenuItemEnabled,
    )
  }

  function focusEdge(edge: 'first' | 'last') {
    const items = getEnabledItems()
    if (!items.length) return
    const target = edge === 'first' ? items[0] : items[items.length - 1]
    target?.focus()
  }

  function onOutsideClick(event: MouseEvent) {
    const target = event.target as Node | null
    if (!target) return
    const container = rootRef.value
    if (container && container.contains(target)) return
    if (!container && (triggerRef.value?.contains(target) || menuRef.value?.contains(target))) {
      return
    }
    close({ restoreFocus: false })
  }

  function open(initialFocus: 'first' | 'last' = 'first') {
    if (isOpen.value) return
    isOpen.value = true
    document.addEventListener('click', onOutsideClick, true)
    options.onOpen?.()
    void nextTick(() => focusEdge(initialFocus))
  }

  function close({ restoreFocus = false }: { restoreFocus?: boolean } = {}) {
    if (!isOpen.value) return
    isOpen.value = false
    document.removeEventListener('click', onOutsideClick, true)
    options.onClose?.()
    if (restoreFocus) {
      triggerRef.value?.focus()
    }
  }

  function toggle() {
    if (isOpen.value) {
      close({ restoreFocus: true })
    } else {
      open('first')
    }
  }

  function onTriggerKeydown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      open('first')
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      open('last')
    }
  }

  function onMenuKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      close({ restoreFocus: true })
      return
    }

    if (event.key === 'Tab') {
      close({ restoreFocus: false })
      return
    }

    const items = getEnabledItems()
    if (!items.length) return

    const active = document.activeElement as HTMLElement | null
    const currentIndex = active ? items.indexOf(active) : -1

    let nextIndex: number | null = null
    if (event.key === 'ArrowDown') {
      nextIndex = currentIndex === -1 ? 0 : (currentIndex + 1) % items.length
    } else if (event.key === 'ArrowUp') {
      nextIndex = currentIndex === -1 ? items.length - 1 : (currentIndex - 1 + items.length) % items.length
    } else if (event.key === 'Home') {
      nextIndex = 0
    } else if (event.key === 'End') {
      nextIndex = items.length - 1
    }

    if (nextIndex === null) return
    event.preventDefault()
    items[nextIndex]?.focus()
  }

  useEscapeLayer(
    () => isOpen.value,
    () => close({ restoreFocus: true }),
  )

  onBeforeUnmount(() => close({ restoreFocus: false }))

  const triggerAttrs = computed(() => ({
    'aria-haspopup': 'menu' as const,
    'aria-expanded': isOpen.value,
    'aria-controls': isOpen.value ? menuId : undefined,
  }))

  const menuAttrs = computed(() => ({
    id: menuId,
    role: 'menu' as const,
  }))

  return {
    isOpen,
    menuId,
    rootRef,
    triggerRef,
    menuRef,
    triggerAttrs,
    menuAttrs,
    open,
    close,
    toggle,
    onTriggerKeydown,
    onMenuKeydown,
  }
}

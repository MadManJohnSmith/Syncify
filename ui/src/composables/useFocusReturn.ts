/**
 * Lightweight focus-return primitive for non-modal overlays such as
 * `ContextMenu` and `PopoverPanel`.
 *
 * Captures the active element before an overlay moves focus, and restores it
 * on keyboard/in-place dismissal while allowing pointer-outside clicks,
 * scroll/blur dismissal, or unmount to skip restoration cleanly.
 */

function isFocusableTarget(el: HTMLElement | null): el is HTMLElement {
  if (!el || !document.contains(el)) return false
  if (typeof el.focus !== 'function') return false
  if ((el as HTMLButtonElement).disabled || el.hasAttribute('disabled')) return false
  if (el.hasAttribute('inert') || el.closest('[inert]')) return false
  return el.tabIndex >= 0 || el.hasAttribute('tabindex') || el.isContentEditable
}

export interface FocusReturnHandle {
  /** Save `target` (or the current `document.activeElement`) as the return target. */
  capture: (target?: HTMLElement | null) => HTMLElement | null
  /** Restore focus to the saved element if it is still connected and focusable. */
  restore: (options?: FocusOptions) => boolean
  /** Discard the saved element without moving focus. */
  skip: () => void
  /** Inspect the currently saved element without consuming it. */
  peek: () => HTMLElement | null
}

export function useFocusReturn(): FocusReturnHandle {
  let previous: HTMLElement | null = null

  function capture(target?: HTMLElement | null): HTMLElement | null {
    if (target !== undefined) {
      previous = target
    } else {
      previous = document.activeElement instanceof HTMLElement ? document.activeElement : null
    }
    return previous
  }

  function restore(options?: FocusOptions): boolean {
    const target = previous
    previous = null
    if (!isFocusableTarget(target)) return false
    target.focus(options)
    return true
  }

  function skip(): void {
    previous = null
  }

  function peek(): HTMLElement | null {
    return previous
  }

  return { capture, restore, skip, peek }
}

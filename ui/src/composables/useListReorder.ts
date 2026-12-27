import { nextTick, ref, type Ref } from 'vue'

export type ReorderDirection = 'prev' | 'next'

export interface UseListReorderReturn {
  statusMessage: Ref<string>
  announceMove: (itemLabel: string, newIndex: number, total: number) => void
  clearStatus: () => void
  restoreFocus: (
    resolveElement: () => HTMLElement | null | undefined,
    options?: { scrollIntoView?: () => void },
  ) => Promise<void>
}

/**
 * Computes the destination index for a single-step adjacent move within bounds.
 * Returns null when the move would leave [0, total - 1] or the list is empty.
 */
export function computeAdjacentIndex(index: number, total: number, delta: -1 | 1): number | null {
  if (total <= 1 || index < 0 || index >= total) return null
  const target = index + delta
  if (target < 0 || target >= total) return null
  return target
}

/**
 * Returns a new array with the item at `fromIndex` moved to `toIndex`.
 * Leaves the order unchanged (shallow copy) if either index is out of bounds.
 */
export function moveItemInList<T>(items: readonly T[], fromIndex: number, toIndex: number): T[] {
  const next = [...items]
  if (
    fromIndex < 0 ||
    fromIndex >= next.length ||
    toIndex < 0 ||
    toIndex >= next.length ||
    fromIndex === toIndex
  ) {
    return next
  }
  const [moved] = next.splice(fromIndex, 1)
  next.splice(toIndex, 0, moved)
  return next
}

/**
 * Resolves the best focusable element inside a moved item's container.
 * When a user activates Move up/left (or Move down/right) and reaches the
 * boundary, that button becomes disabled; fall back to the opposite enabled
 * reorder button or the container itself so focus never drops to document.body.
 */
export function resolveReorderFocusTarget(
  container: HTMLElement | null | undefined,
  preferredDirection?: ReorderDirection,
): HTMLElement | null {
  if (!container) return null
  if (preferredDirection) {
    const opposite: ReorderDirection = preferredDirection === 'prev' ? 'next' : 'prev'
    const preferredBtn = container.querySelector<HTMLButtonElement>(
      `button[data-reorder-control="${preferredDirection}"]`,
    )
    if (preferredBtn && !preferredBtn.disabled) return preferredBtn
    const oppositeBtn = container.querySelector<HTMLButtonElement>(
      `button[data-reorder-control="${opposite}"]`,
    )
    if (oppositeBtn && !oppositeBtn.disabled) return oppositeBtn
  }
  return container
}

/**
 * Shared composable for accessible list reordering:
 * - Polite live-region status message (WCAG 2.2 SC 4.1.3 / ARIA22)
 * - Post-nextTick focus restoration (including virtualized list scroll hooks)
 */
export function useListReorder(): UseListReorderReturn {
  const statusMessage = ref('')

  function announceMove(itemLabel: string, newIndex: number, total: number) {
    const label = itemLabel.trim() || 'Item'
    statusMessage.value = `Moved ${label} to position ${newIndex + 1} of ${total}`
  }

  function clearStatus() {
    statusMessage.value = ''
  }

  async function restoreFocus(
    resolveElement: () => HTMLElement | null | undefined,
    options?: { scrollIntoView?: () => void },
  ) {
    options?.scrollIntoView?.()
    await nextTick()
    const target = resolveElement()
    if (!target) return
    if (target instanceof HTMLButtonElement && target.disabled) return
    target.focus()
  }

  return {
    statusMessage,
    announceMove,
    clearStatus,
    restoreFocus,
  }
}

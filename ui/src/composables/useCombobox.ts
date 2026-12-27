import { computed, ref, toValue, useId, watch, type MaybeRefOrGetter, type Ref } from 'vue'

export interface UseComboboxOptions {
  /** Number of currently rendered options. */
  count: MaybeRefOrGetter<number>
  /** Whether the listbox popup is currently expanded (defaults to `count > 0`). */
  expanded?: MaybeRefOrGetter<boolean>
  /** Optional external active index ref to keep caller state synchronized. */
  activeIndex?: Ref<number>
  /** Optional deterministic ID prefix (defaults to Vue `useId()`). */
  idPrefix?: string
  /** Wrap around on ArrowDown / ArrowUp (defaults to `true`). */
  loop?: boolean
  /** Called before ArrowDown advances; allows callers to reveal paginated results. */
  onBeforeMoveDown?: (currentIndex: number) => void
  /** Called after keyboard navigation changes the active option index. */
  onMove?: (nextIndex: number) => void
  /** Called when Escape is pressed on the combobox input. */
  onEscape?: (event: KeyboardEvent) => void
}

/**
 * ARIA 1.2 combobox + listbox helper for search inputs that keep DOM focus in
 * the text field while moving selection via `aria-activedescendant`.
 */
export function useCombobox(options: UseComboboxOptions) {
  const prefix = options.idPrefix ?? useId()
  const listboxId = `${prefix}-listbox`
  const loop = options.loop ?? true
  const activeIndex = options.activeIndex ?? ref(-1)

  const total = computed(() => Math.max(0, toValue(options.count)))
  const isExpanded = computed(() =>
    options.expanded !== undefined ? Boolean(toValue(options.expanded)) : total.value > 0,
  )

  function optionId(index: number): string {
    return `${prefix}-option-${index}`
  }

  function syncActiveIndex() {
    if (!isExpanded.value || total.value === 0) {
      activeIndex.value = -1
      return
    }
    if (activeIndex.value < 0) {
      activeIndex.value = 0
    } else if (activeIndex.value >= total.value) {
      activeIndex.value = total.value - 1
    }
  }

  watch([total, isExpanded], syncActiveIndex, { immediate: true })

  const activeDescendant = computed<string | undefined>(() => {
    if (!isExpanded.value || total.value === 0) return undefined
    if (activeIndex.value < 0 || activeIndex.value >= total.value) return undefined
    return optionId(activeIndex.value)
  })

  const ownedOptionIds = computed<string | undefined>(() => {
    if (!isExpanded.value || total.value === 0) return undefined
    return Array.from({ length: total.value }, (_, index) => optionId(index)).join(' ')
  })

  const inputAttrs = computed(() => ({
    role: 'combobox' as const,
    'aria-autocomplete': 'list' as const,
    'aria-expanded': isExpanded.value,
    'aria-controls': isExpanded.value ? listboxId : undefined,
    'aria-activedescendant': activeDescendant.value,
  }))

  const listboxAttrs = computed(() => ({
    id: listboxId,
    role: 'listbox' as const,
    'aria-owns': ownedOptionIds.value,
  }))

  function optionAttrs(index: number) {
    const selected = isExpanded.value && index >= 0 && index < total.value && activeIndex.value === index
    return {
      id: optionId(index),
      role: 'option' as const,
      'aria-selected': selected,
    }
  }

  function setActiveIndex(index: number) {
    if (total.value === 0) {
      activeIndex.value = -1
      return
    }
    activeIndex.value = Math.max(0, Math.min(index, total.value - 1))
  }

  function onKeydown(event: KeyboardEvent): boolean {
    if (event.key === 'Escape') {
      if (!options.onEscape) return false
      event.preventDefault()
      options.onEscape(event)
      return true
    }

    if (event.key === 'ArrowDown') {
      event.preventDefault()
      const current = activeIndex.value
      options.onBeforeMoveDown?.(current)
      const count = total.value
      if (count === 0) {
        activeIndex.value = -1
        return true
      }
      const next =
        current < 0
          ? 0
          : current < count - 1
            ? current + 1
            : loop
              ? 0
              : count - 1
      activeIndex.value = next
      options.onMove?.(next)
      return true
    }

    if (event.key === 'ArrowUp') {
      event.preventDefault()
      const count = total.value
      if (count === 0) {
        activeIndex.value = -1
        return true
      }
      const current = activeIndex.value
      const next =
        current > 0
          ? current - 1
          : loop
            ? count - 1
            : 0
      activeIndex.value = next
      options.onMove?.(next)
      return true
    }

    if (event.key === 'Home') {
      if (total.value === 0) return false
      event.preventDefault()
      activeIndex.value = 0
      options.onMove?.(0)
      return true
    }

    if (event.key === 'End') {
      if (total.value === 0) return false
      event.preventDefault()
      const last = total.value - 1
      activeIndex.value = last
      options.onMove?.(last)
      return true
    }

    return false
  }

  return {
    activeIndex,
    isExpanded,
    listboxId,
    activeDescendant,
    ownedOptionIds,
    inputAttrs,
    listboxAttrs,
    optionId,
    optionAttrs,
    setActiveIndex,
    onKeydown,
  }
}

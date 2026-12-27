import { computed, nextTick, toValue, useId, type MaybeRefOrGetter, type Ref } from 'vue'

export interface TablistItem<T extends string = string> {
  value: T
  disabled?: boolean
}

export interface UseTablistOptions<T extends string = string> {
  /** Reactive list of tabs in visual order. */
  tabs: MaybeRefOrGetter<readonly TablistItem<T>[]>
  /** Reactive active tab value (Ref or getter). */
  active: Ref<T> | (() => T)
  /** Selection handler; defaults to assigning `active.value = value` when `active` is a Ref. */
  onSelect?: (value: T) => void
  /** Optional deterministic ID prefix (defaults to Vue `useId()`). */
  idPrefix?: MaybeRefOrGetter<string | undefined>
  /** Optional custom tab ID generator. */
  tabId?: (value: T) => string
  /** Optional custom panel ID generator. */
  panelId?: (value: T) => string
  /** Whether tabs emit `aria-controls` pointing at their panel IDs (defaults to `true`). */
  controlsPanels?: MaybeRefOrGetter<boolean>
}

/**
 * ARIA 1.2 tablist helper providing roving tabindex, ArrowLeft/ArrowRight/Home/End
 * keyboard navigation over enabled tabs, and deterministic tab/panel ID pairs.
 */
export function useTablist<T extends string = string>(options: UseTablistOptions<T>) {
  const fallbackPrefix = useId()

  const prefix = computed(() => {
    const provided = options.idPrefix !== undefined ? toValue(options.idPrefix) : undefined
    return provided || fallbackPrefix
  })

  const items = computed(() => toValue(options.tabs))

  const activeValue = computed<T>(() =>
    typeof options.active === 'function' ? options.active() : options.active.value,
  )

  const controlsPanels = computed(() =>
    options.controlsPanels !== undefined ? Boolean(toValue(options.controlsPanels)) : true,
  )

  function tabId(value: T): string {
    return options.tabId ? options.tabId(value) : `${prefix.value}-tab-${value}`
  }

  function panelId(value: T): string {
    return options.panelId ? options.panelId(value) : `${prefix.value}-panel-${value}`
  }

  const focusableTabValue = computed<T | undefined>(() => {
    const list = items.value
    const selectedEnabled = list.find((item) => item.value === activeValue.value && !item.disabled)
    if (selectedEnabled) return selectedEnabled.value
    return list.find((item) => !item.disabled)?.value
  })

  function tabIndexFor(value: T): 0 | -1 {
    const entry = items.value.find((item) => item.value === value)
    if (entry?.disabled) return -1
    return focusableTabValue.value === value ? 0 : -1
  }

  function getTabAttrs(value: T) {
    return {
      id: tabId(value),
      role: 'tab' as const,
      'aria-selected': activeValue.value === value,
      'aria-controls': controlsPanels.value ? panelId(value) : undefined,
      tabindex: tabIndexFor(value),
      'data-tab-value': value,
    }
  }

  function getPanelAttrs(value: T) {
    return {
      id: panelId(value),
      role: 'tabpanel' as const,
      'aria-labelledby': tabId(value),
    }
  }

  function select(value: T) {
    if (options.onSelect) {
      options.onSelect(value)
    } else if (typeof options.active !== 'function') {
      options.active.value = value
    }
  }

  function focusTabElement(container: HTMLElement | null, value: T) {
    const byData = Array.from(container?.querySelectorAll<HTMLElement>('[data-tab-value]') ?? []).find(
      (el) => el.dataset.tabValue === value,
    )
    if (byData) {
      byData.focus()
      return
    }
    document.getElementById(tabId(value))?.focus()
  }

  function onKeydown(event: KeyboardEvent) {
    const enabled = items.value.filter((item) => !item.disabled)
    if (!enabled.length) return

    const targetEl = (event.target as HTMLElement | null)?.closest<HTMLElement>('[role="tab"]')
    const targetValue = targetEl?.dataset.tabValue as T | undefined
    const currentPos = enabled.findIndex(
      (item) => item.value === (targetValue ?? activeValue.value),
    )
    const startPos = currentPos === -1 ? 0 : currentPos

    let nextItem: TablistItem<T> | undefined
    if (event.key === 'ArrowRight') {
      nextItem = enabled[(startPos + 1) % enabled.length]
    } else if (event.key === 'ArrowLeft') {
      nextItem = enabled[(startPos - 1 + enabled.length) % enabled.length]
    } else if (event.key === 'Home') {
      nextItem = enabled[0]
    } else if (event.key === 'End') {
      nextItem = enabled[enabled.length - 1]
    } else {
      return
    }

    if (!nextItem) return
    event.preventDefault()
    select(nextItem.value)

    const currentTarget = event.currentTarget as HTMLElement | null
    const container =
      currentTarget?.getAttribute('role') === 'tablist'
        ? currentTarget
        : currentTarget?.closest<HTMLElement>('[role="tablist"]') ?? currentTarget?.parentElement ?? null
    void nextTick(() => focusTabElement(container, nextItem.value))
  }

  return {
    tabId,
    panelId,
    tabIndexFor,
    getTabAttrs,
    getPanelAttrs,
    onKeydown,
  }
}

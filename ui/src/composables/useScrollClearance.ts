import {
  computed,
  inject,
  onBeforeUnmount,
  provide,
  reactive,
  ref,
  watch,
  type ComputedRef,
  type InjectionKey,
  type Ref,
} from 'vue'

/** Default vertical breathing room added above sticky headers and top overlays (WCAG 2.2 SC 2.4.11 / C43). */
export const DEFAULT_SCROLL_CLEARANCE_BUFFER_PX = 12

export interface ScrollClearanceContext {
  registerTopClearance: (id: symbol, value: string) => void
  unregisterTopClearance: (id: symbol) => void
}

const SCROLL_CLEARANCE_KEY: InjectionKey<ScrollClearanceContext> = Symbol('scroll-clearance')

/** Normalizes a numeric px value or CSS length string into a CSS length, or undefined if unset. */
export function formatScrollClearance(value: number | string | undefined): string | undefined {
  if (value === undefined) return undefined
  if (typeof value === 'number') {
    return Number.isFinite(value) && value > 0 ? `${value}px` : '0px'
  }
  const trimmed = value.trim()
  return trimmed.length > 0 ? trimmed : undefined
}

/**
 * Provides a scroll-clearance registration context for container primitives
 * (`BaseModal`, `ScrollRegion`) so sticky descendants (e.g. `DataTable`)
 * can publish `--scroll-clearance-top` onto the enclosing scrollport.
 */
export function provideScrollClearance(
  explicitTop?: () => number | string | undefined,
): {
  clearanceTop: ComputedRef<string | undefined>
  clearanceStyle: ComputedRef<Record<string, string> | undefined>
} {
  const registered = reactive(new Map<symbol, string>())

  const context: ScrollClearanceContext = {
    registerTopClearance(id, value) {
      registered.set(id, value)
    },
    unregisterTopClearance(id) {
      registered.delete(id)
    },
  }

  provide(SCROLL_CLEARANCE_KEY, context)

  const clearanceTop = computed<string | undefined>(() => {
    const explicit = explicitTop ? formatScrollClearance(explicitTop()) : undefined
    if (explicit !== undefined) return explicit

    let bestPx = 0
    let fallbackCss: string | undefined
    for (const val of registered.values()) {
      const pxMatch = /^(\d+(?:\.\d+)?)px$/.exec(val.trim())
      if (pxMatch) {
        const px = Number(pxMatch[1])
        if (px > bestPx) bestPx = px
      } else if (val.trim() && val.trim() !== '0' && val.trim() !== '0px') {
        fallbackCss = val.trim()
      }
    }
    if (bestPx > 0) return `${bestPx}px`
    return fallbackCss
  })

  const clearanceStyle = computed<Record<string, string> | undefined>(() => {
    const value = clearanceTop.value
    if (value === undefined) return undefined
    return { '--scroll-clearance-top': value }
  })

  return { clearanceTop, clearanceStyle }
}

export function useScrollClearanceContext(): ScrollClearanceContext | null {
  return inject(SCROLL_CLEARANCE_KEY, null)
}

/**
 * Measures a live DOM element's rendered height via `ResizeObserver` while active
 * and returns `${height + bufferPx}px`, or `'0px'` when inactive.
 */
export function useElementHeightClearance(
  elementRef: Ref<HTMLElement | null>,
  options: {
    active?: () => boolean
    bufferPx?: number
    fallbackHeightPx?: number
  } = {},
): ComputedRef<string> {
  const bufferPx = options.bufferPx ?? DEFAULT_SCROLL_CLEARANCE_BUFFER_PX
  const fallbackHeightPx = options.fallbackHeightPx ?? 0
  const measuredHeight = ref(0)

  const isActive = computed(() => (options.active ? options.active() : elementRef.value !== null))

  function measure(el: HTMLElement | null) {
    if (!el) {
      measuredHeight.value = 0
      return
    }
    const rectHeight = typeof el.getBoundingClientRect === 'function'
      ? Math.ceil(el.getBoundingClientRect().height)
      : 0
    const next = el.offsetHeight || rectHeight
    measuredHeight.value = next > 0 ? next : fallbackHeightPx
  }

  watch(
    [elementRef, isActive],
    ([el, active], _, onCleanup) => {
      if (!active || !el) {
        measuredHeight.value = 0
        return
      }
      measure(el)
      if (typeof ResizeObserver !== 'undefined') {
        const observer = new ResizeObserver((entries) => {
          const entry = entries[0]
          const borderBoxHeight = Math.ceil(entry?.borderBoxSize?.[0]?.blockSize ?? 0)
          const elHeight = el.offsetHeight || (typeof el.getBoundingClientRect === 'function'
            ? Math.ceil(el.getBoundingClientRect().height)
            : 0)
          const contentHeight = Math.ceil(entry?.contentRect?.height ?? 0)
          const observed = borderBoxHeight || elHeight || contentHeight
          if (observed > 0) {
            measuredHeight.value = observed
          } else {
            measure(el)
          }
        })
        observer.observe(el)
        onCleanup(() => observer.disconnect())
      }
    },
    { immediate: true, flush: 'post' },
  )

  onBeforeUnmount(() => {
    measuredHeight.value = 0
  })

  return computed(() => {
    if (!isActive.value) return '0px'
    const height = measuredHeight.value > 0 ? measuredHeight.value : fallbackHeightPx
    return height > 0 ? `${height + bufferPx}px` : '0px'
  })
}

/**
 * Finds the nearest ancestor vertical scroll container (used by sticky primitives
 * like `DataTable` when mounted outside a `BaseModal` or `ScrollRegion` provider).
 */
export function findNearestScrollContainer(el: HTMLElement | null): HTMLElement | null {
  let current = el?.parentElement ?? null
  while (current && current !== document.body && current !== document.documentElement) {
    if (
      current.classList.contains('modal-body') ||
      current.classList.contains('scroll-region') ||
      /\boverflow-(?:y-)?(?:auto|scroll)\b/.test(current.className)
    ) {
      return current
    }
    if (typeof window !== 'undefined' && typeof window.getComputedStyle === 'function') {
      const overflowY = window.getComputedStyle(current).overflowY
      if (overflowY === 'auto' || overflowY === 'scroll') {
        return current
      }
    }
    current = current.parentElement
  }
  return null
}

import {
  computed,
  getCurrentInstance,
  inject,
  onScopeDispose,
  toValue,
  watch,
  type ComputedRef,
  type MaybeRefOrGetter,
} from 'vue'
import * as VueRouter from 'vue-router'
import { confirm } from '@/composables/useToast'

export interface UnsavedChangesGuardOptions {
  title?: string
  message?: string
  confirmLabel?: string
  cancelLabel?: string
  /** Register Vue Router `onBeforeRouteLeave` guard (default: true). */
  routeGuard?: boolean
  /** Register `window` `beforeunload` listener while dirty (default: true). */
  beforeUnload?: boolean
}

export type UnsavedChangesPromptOverrides = Partial<
  Pick<UnsavedChangesGuardOptions, 'title' | 'message' | 'confirmLabel' | 'cancelLabel'>
>

const DEFAULT_TITLE = 'Unsaved changes'
const DEFAULT_MESSAGE = 'You have unsaved changes that will be lost. Discard them?'
const DEFAULT_CONFIRM_LABEL = 'Discard changes'
const DEFAULT_CANCEL_LABEL = 'Keep editing'

/** Normalizes text values so null/undefined/whitespace-only differences do not trigger false dirty states. */
export function normalizeText(value: string | null | undefined): string {
  return (value ?? '').trim()
}

/** Normalizes multiline text (e.g. lyrics) by unifying line endings and trimming surrounding whitespace. */
export function normalizeMultilineText(value: string | null | undefined): string {
  return (value ?? '').replace(/\r\n/g, '\n').trim()
}

/** Normalizes numeric inputs (including empty strings from `<input type="number">`) to `number | null`. */
export function normalizeNumber(value: number | string | null | undefined): number | null {
  if (value === null || value === undefined || value === '') return null
  if (typeof value === 'string') {
    const trimmed = value.trim()
    if (!trimmed) return null
    const parsed = Number(trimmed)
    return Number.isFinite(parsed) ? parsed : null
  }
  return Number.isFinite(value) ? value : null
}

/**
 * Shared dirty-state guard for editors and form modals.
 *
 * - Exposes `confirmDiscard()` backed by the in-app `confirm()` dialog queue.
 * - Registers `window` `beforeunload` only while `isDirty` is true and cleans up on unmount.
 * - Registers Vue Router `onBeforeRouteLeave` when mounted inside an active route.
 * - Clean transitions pass through immediately with zero prompts.
 */
export function useUnsavedChangesGuard(
  dirtySource: MaybeRefOrGetter<boolean>,
  options: UnsavedChangesGuardOptions = {},
): {
  isDirty: ComputedRef<boolean>
  confirmDiscard: (overrides?: UnsavedChangesPromptOverrides) => Promise<boolean>
} {
  const isDirty = computed(() => Boolean(toValue(dirtySource)))
  let pendingConfirm: Promise<boolean> | null = null
  let beforeUnloadAttached = false

  function handleBeforeUnload(event: BeforeUnloadEvent) {
    if (!isDirty.value) return
    event.preventDefault()
    event.returnValue = ''
  }

  function attachBeforeUnload() {
    if (beforeUnloadAttached || typeof window === 'undefined') return
    window.addEventListener('beforeunload', handleBeforeUnload)
    beforeUnloadAttached = true
  }

  function detachBeforeUnload() {
    if (!beforeUnloadAttached || typeof window === 'undefined') return
    window.removeEventListener('beforeunload', handleBeforeUnload)
    beforeUnloadAttached = false
  }

  if (options.beforeUnload !== false) {
    watch(
      isDirty,
      (dirty) => {
        if (dirty) attachBeforeUnload()
        else detachBeforeUnload()
      },
      { immediate: true },
    )
    onScopeDispose(detachBeforeUnload)
  }

  async function confirmDiscard(overrides: UnsavedChangesPromptOverrides = {}): Promise<boolean> {
    if (!isDirty.value) return true
    if (pendingConfirm) return pendingConfirm

    const title = overrides.title ?? options.title ?? DEFAULT_TITLE
    const message = overrides.message ?? options.message ?? DEFAULT_MESSAGE
    const confirmLabel = overrides.confirmLabel ?? options.confirmLabel ?? DEFAULT_CONFIRM_LABEL
    const cancelLabel = overrides.cancelLabel ?? options.cancelLabel ?? DEFAULT_CANCEL_LABEL

    pendingConfirm = confirm(message, {
      title,
      variant: 'warning',
      confirmLabel,
      cancelLabel,
    }).finally(() => {
      pendingConfirm = null
    })

    return pendingConfirm
  }

  if (options.routeGuard !== false && getCurrentInstance()) {
    // Only register when a Vue Router matched route is actually provided so
    // unit tests that mount views/modals without a router (or with partial mocks) emit no warnings.
    try {
      const routeKey = VueRouter.matchedRouteKey
      const registerRouteLeave = VueRouter.onBeforeRouteLeave
      if (routeKey && typeof registerRouteLeave === 'function') {
        const matchedRoute = inject(routeKey, null)
        if (matchedRoute) {
          registerRouteLeave(async () => {
            if (!isDirty.value) return true
            return confirmDiscard()
          })
        }
      }
    } catch {
      // Partial vi.mock('vue-router') in unit tests may omit matchedRouteKey/onBeforeRouteLeave.
    }
  }

  return {
    isDirty,
    confirmDiscard,
  }
}

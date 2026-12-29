import { computed, toValue, type ComputedRef, type MaybeRefOrGetter } from 'vue'
import { nextFormId } from '@/utils/formId'

export interface UseFieldErrorOptions {
  /** Base field ID used to derive `${fieldId}-error` when `errorId` is omitted. */
  fieldId?: MaybeRefOrGetter<string | undefined>
  /** Explicit ID for the error element (e.g. a shared form-level alert). */
  errorId?: MaybeRefOrGetter<string | undefined>
  /** Current error message or boolean invalid flag. */
  error: MaybeRefOrGetter<string | boolean | null | undefined>
  /** Optional description/hint ID(s) to preserve alongside `errorId` in `aria-describedby`. */
  describedBy?: MaybeRefOrGetter<string | Array<string | null | undefined | false> | null | undefined>
}

export interface UseFieldErrorReturn {
  /** Stable ID to place on the error message element. */
  errorId: ComputedRef<string>
  /** Whether the field is currently in an invalid state. */
  isInvalid: ComputedRef<boolean>
  /** Binding for `:aria-invalid` (`true` when invalid, `undefined` when valid). */
  ariaInvalid: ComputedRef<true | undefined>
  /** Space-separated ID list for `:aria-describedby`, or `undefined` when empty. */
  describedBy: ComputedRef<string | undefined>
}

/**
 * Computes stable `errorId`, `ariaInvalid`, and `describedBy` bindings for form
 * controls so validation errors are programmatically linked via `aria-describedby`
 * without dropping existing helper/subtitle descriptions.
 */
export function useFieldError(options: UseFieldErrorOptions): UseFieldErrorReturn {
  const fallbackErrorId = nextFormId('field-error')

  const errorId = computed(() => {
    const explicit = toValue(options.errorId)?.trim()
    if (explicit) return explicit
    const field = toValue(options.fieldId)?.trim()
    if (field) return `${field}-error`
    return fallbackErrorId
  })

  const isInvalid = computed(() => {
    const val = toValue(options.error)
    if (typeof val === 'boolean') return val
    if (typeof val === 'string') return val.trim().length > 0
    return false
  })

  const ariaInvalid = computed<true | undefined>(() => (isInvalid.value ? true : undefined))

  const describedBy = computed<string | undefined>(() => {
    const ids: string[] = []
    if (isInvalid.value) {
      ids.push(errorId.value)
    }

    const extra = toValue(options.describedBy)
    if (typeof extra === 'string') {
      for (const token of extra.trim().split(/\s+/)) {
        if (token && !ids.includes(token)) ids.push(token)
      }
    } else if (Array.isArray(extra)) {
      for (const item of extra) {
        if (typeof item === 'string') {
          for (const token of item.trim().split(/\s+/)) {
            if (token && !ids.includes(token)) ids.push(token)
          }
        }
      }
    }

    return ids.length > 0 ? ids.join(' ') : undefined
  })

  return {
    errorId,
    isInvalid,
    ariaInvalid,
    describedBy,
  }
}

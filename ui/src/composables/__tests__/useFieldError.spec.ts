import { describe, expect, it } from 'vitest'
import { ref } from 'vue'
import { useFieldError } from '@/composables/useFieldError'

describe('useFieldError', () => {
  it('derives errorId from fieldId and toggles ariaInvalid and describedBy reactively', () => {
    const error = ref('')
    const { errorId, isInvalid, ariaInvalid, describedBy } = useFieldError({
      fieldId: 'proxy-host',
      error,
      describedBy: 'proxy-host-subtitle',
    })

    expect(errorId.value).toBe('proxy-host-error')
    expect(isInvalid.value).toBe(false)
    expect(ariaInvalid.value).toBeUndefined()
    expect(describedBy.value).toBe('proxy-host-subtitle')

    error.value = 'Enter a valid host name.'
    expect(isInvalid.value).toBe(true)
    expect(ariaInvalid.value).toBe(true)
    expect(describedBy.value).toBe('proxy-host-error proxy-host-subtitle')

    error.value = '   '
    expect(isInvalid.value).toBe(false)
    expect(ariaInvalid.value).toBeUndefined()
    expect(describedBy.value).toBe('proxy-host-subtitle')
  })

  it('prefers explicit errorId and supports boolean error states without extra descriptions', () => {
    const invalid = ref(false)
    const { errorId, ariaInvalid, describedBy } = useFieldError({
      fieldId: 'split-value',
      errorId: 'shared-alert',
      error: invalid,
    })

    expect(errorId.value).toBe('shared-alert')
    expect(ariaInvalid.value).toBeUndefined()
    expect(describedBy.value).toBeUndefined()

    invalid.value = true
    expect(ariaInvalid.value).toBe(true)
    expect(describedBy.value).toBe('shared-alert')
  })

  it('generates a stable fallback errorId when neither fieldId nor errorId is given', () => {
    const a = useFieldError({ error: 'Required' })
    const b = useFieldError({ error: 'Required' })

    expect(a.errorId.value).toMatch(/^field-error-\d+$/)
    expect(a.errorId.value).not.toBe(b.errorId.value)
    expect(a.describedBy.value).toBe(a.errorId.value)
  })
})

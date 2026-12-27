let counter = 0

/**
 * Deterministic, unique ID generator for form controls, labels, descriptions,
 * and tooltips. Compatible with Vue ^3.4.0 (prior to Vue 3.5's `useId()`).
 */
export function nextFormId(prefix = 'field'): string {
  counter += 1
  return `${prefix}-${counter}`
}

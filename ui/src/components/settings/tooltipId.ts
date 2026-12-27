import { nextFormId } from '@/utils/formId'

/** Stable, unique id for a help tooltip so `aria-describedby` can point at it. */
export function nextTooltipId(prefix = 'settings-tip'): string {
  return nextFormId(prefix)
}

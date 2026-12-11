let counter = 0

/** Stable, unique id for a help tooltip so `aria-describedby` can point at it. */
export function nextTooltipId(prefix = 'settings-tip'): string {
  counter += 1
  return `${prefix}-${counter}`
}

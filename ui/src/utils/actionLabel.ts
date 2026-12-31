/**
 * Builds an item-scoped accessible label by prefixing the visible action text
 * before the trimmed item name (`"<action> <item>"`), falling back to the
 * action alone when no item name is available.
 *
 * Keeping the visible action text at the start satisfies WCAG 2.2 SC 2.5.3
 * (Label in Name) while providing unique item context for SC 2.4.4, SC 2.4.6,
 * and SC 4.1.2.
 */
export function formatActionLabel(action: string, item?: string | null): string {
  const trimmedAction = action.trim()
  const trimmedItem = item?.trim() ?? ''
  return trimmedItem ? `${trimmedAction} ${trimmedItem}` : trimmedAction
}

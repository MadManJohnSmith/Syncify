/**
 * Shared guard for Ctrl+A / Cmd+A list selection (QA WP-9: X-63).
 *
 * Ignores typing targets (inputs, textareas, selects, contenteditable),
 * menus, already-handled events, and (unless opted in) open modals/dialogs.
 */
import { isTypingTarget } from '@/composables/useKeyboardShortcuts'

export function isSelectAllShortcut(
  event: KeyboardEvent,
  options: { allowInsideModal?: boolean } = {},
): boolean {
  if (event.defaultPrevented) return false
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return false
  if (event.key.toLowerCase() !== 'a') return false
  if (isTypingTarget(event.target)) return false
  const target = event.target instanceof Element ? event.target : null
  if (target?.closest('[role="menu"]')) return false
  if (!options.allowInsideModal && typeof document !== 'undefined') {
    if (target?.closest('[aria-modal="true"], [role="dialog"], [role="alertdialog"]')) return false
    if (document.querySelector('[aria-modal="true"], [role="dialog"], [role="alertdialog"]')) return false
  }
  return true
}

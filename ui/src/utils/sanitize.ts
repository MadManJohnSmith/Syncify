/**
 * Utility functions for HTML sanitization and escaping
 * Mitigates XSS vulnerabilities when rendering dynamic content or search highlights
 */

const HTML_ESCAPE_MAP: Record<string, string> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
}

/**
 * Escapes HTML control characters (&, <, >, ", ') to their corresponding safe entities.
 */
export function escapeHtml(str: string | null | undefined): string {
  if (str === null || str === undefined) return ''
  const s = typeof str === 'string' ? str : String(str)
  if (s.length === 0) return ''
  return s.replace(/[&<>"']/g, (char) => HTML_ESCAPE_MAP[char] || char)
}

/**
 * Escapes regex special characters to prevent invalid syntax or ReDoS when building dynamic RegExps.
 */
export function escapeRegex(str: string | null | undefined): string {
  if (str === null || str === undefined) return ''
  const s = typeof str === 'string' ? str : String(str)
  if (s.length === 0) return ''
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

export const escapeRegExp = escapeRegex

/**
 * Safely highlights matching text substrings by escaping HTML entities and regex metacharacters.
 */
export function highlightMatch(text: string, query: string): string {
  const escapedText = escapeHtml(text)
  const q = (query || '').trim()
  if (!q) return escapedText
  const safeQuery = escapeRegExp(escapeHtml(q))
  const regex = new RegExp(`(${safeQuery})`, 'gi')
  return escapedText.replace(regex, (_match, p1) => `<mark class="rounded bg-accent-soft px-0.5 text-accent-ink">${p1}</mark>`)
}

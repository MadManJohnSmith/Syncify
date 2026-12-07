/**
 * Security Test Suite: TASK-89 / SEC-005
 * Validates HTML sanitization and XSS mitigation in search/command palettes.
 */
import { describe, it, expect } from 'vitest'
import { highlightMatch } from '@/utils/sanitize'

describe('TASK-89 / SEC-005: Security Sanitization & Tauri Hardening', () => {
  describe('Safe Search Highlighting (highlightMatch)', () => {
    it('wraps matching text in <mark> without unescaping malicious HTML in source text', () => {
      const maliciousTitle = '<img src=x onerror=alert(1)> Bohemian Rhapsody'
      const highlighted = highlightMatch(maliciousTitle, 'Bohemian')

      // Must escape dangerous tags
      expect(highlighted).toContain('&lt;img src=x onerror=alert(1)&gt;')
      expect(highlighted).not.toMatch(/<img\s+src=x/i)

      // Must safely wrap match in mark tag
      expect(highlighted).toContain('<mark class="bg-yellow-200 dark:bg-yellow-500/30 rounded px-0.5">Bohemian</mark>')
    })

    it('prevents HTML injection through the search query itself', () => {
      const title = 'Normal Song Title'
      const maliciousQuery = '<script>alert(1)</script>'
      const highlighted = highlightMatch(title, maliciousQuery)

      expect(highlighted).not.toContain('<script>')
      expect(highlighted).not.toContain('</script>')
      expect(highlighted).toBe('Normal Song Title')
    })

    it('handles regex special metacharacters without throwing SyntaxError or ReDoS', () => {
      const text = 'Track [Special Edition] (feat. Artist) + Bonus & More \\ C:\\'
      const dangerousQueries = ['[', ']', '*', '+', '(', ')', '?', '\\', '^', '$', '{', '}', '|', '[a-z', '.*']

      for (const q of dangerousQueries) {
        expect(() => highlightMatch(text, q)).not.toThrow()
        const res = highlightMatch(text, q)
        expect(typeof res).toBe('string')
      }
    })
  })
})

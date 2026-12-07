/**
 * Unit tests for HTML sanitization, entity escaping, and XSS prevention (TASK-08)
 */
import { describe, it, expect } from 'vitest'
import { sanitizeHtml } from '../../utils/sanitize'

describe('sanitize utilities (TASK-08)', () => {
  describe('sanitizeHtml', () => {
    it('removes executable tags and blocks (<script>, <iframe>, <object>, etc.)', () => {
      const malicious = '<p>Normal text</p><script>alert("xss")</script><iframe src="//evil.com"></iframe>'
      const cleaned = sanitizeHtml(malicious)
      expect(cleaned).not.toContain('<script')
      expect(cleaned).not.toContain('alert("xss")')
      expect(cleaned).not.toContain('<iframe')
      expect(cleaned).toContain('<p>Normal text</p>')
    })

    it('removes inline event handlers like onerror and onload', () => {
      const malicious = '<img src="cover.jpg" onerror="alert(1)" onload="evil()">'
      const cleaned = sanitizeHtml(malicious)
      expect(cleaned).not.toContain('onerror')
      expect(cleaned).not.toContain('onload')
      expect(cleaned).toContain('<img src="cover.jpg">')
    })

    it('neutralizes javascript: URLs in href and src attributes', () => {
      const malicious = '<a href="javascript:alert(1)">Click me</a><a href=\'javascript:evil()\'>Other</a>'
      const cleaned = sanitizeHtml(malicious)
      expect(cleaned).not.toContain('javascript:')
      expect(cleaned).toContain('<a href="#">Click me</a>')
      expect(cleaned).toContain('<a href="#">Other</a>')
    })
  })
})

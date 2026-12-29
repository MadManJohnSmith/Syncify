/**
 * Unit tests for HTML sanitization, entity escaping, and XSS prevention (TASK-08)
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { escapeHtml } from '../../utils/sanitize'
import CommandPalette from '../../components/CommandPalette.vue'
import * as libraryApi from '../../api/library'

vi.mock('vue-router', () => ({
  useRouter: () => ({
    push: vi.fn(),
  }),
}))

vi.mock('../../api/library', () => ({
  searchTracks: vi.fn(),
}))

describe('sanitize utilities (TASK-08)', () => {
  describe('escapeHtml', () => {

    it('escapes &, <, >, ", and \' characters properly', () => {
      expect(escapeHtml('Tom & Jerry "Special" <Edition> \'2024\'')).toBe(
        'Tom &amp; Jerry &quot;Special&quot; &lt;Edition&gt; &#39;2024&#39;'
      )
    })
  })

  describe('CommandPalette XSS mitigation', () => {
    beforeEach(() => {
      vi.clearAllMocks()
      document.body.innerHTML = ''
    })

    afterEach(() => {
      document.body.innerHTML = ''
    })

    it('does not render unescaped executable tags when tracks have malicious titles', async () => {
      const maliciousTrack = {
        id: 1,
        title: '<img src=x onerror=alert(1)>Malicious Title',
        artist: 'Unknown',
        album: 'Unknown',
        duration_secs: 180,
        service: 'local',
        quality: 'FLAC',
      }

      vi.mocked(libraryApi.searchTracks).mockResolvedValue({
        tracks: [maliciousTrack as any],
        total: 1,
        offset: 0,
        limit: 10,
        has_more: false,
      })

      const wrapper = mount(CommandPalette, {
        attachTo: document.body,
      })

      // Open palette
      wrapper.vm.open()
      await flushPromises()

      // Set search query that triggers search via teleported input
      const input = document.body.querySelector('input')
      expect(input).not.toBeNull()
      vi.useFakeTimers()
      try {
        input!.value = 'Malicious'
        input!.dispatchEvent(new Event('input'))
        await flushPromises()

        // Allow debounce/search promise to settle
        await vi.advanceTimersByTimeAsync(350)
      } finally {
        vi.useRealTimers()
      }
      await flushPromises()

      const html = document.body.innerHTML
      // Should NOT contain a live unescaped <img> with onerror
      expect(html).not.toMatch(/<img\s+src=x\s+onerror/i)
      // Should contain escaped entity
      expect(html).toContain('&lt;img src=x onerror=alert(1)&gt;')

      wrapper.unmount()
      document.body.innerHTML = ''
    })
  })



})

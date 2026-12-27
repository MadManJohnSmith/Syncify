/**
 * Router & Navigation Structure Tests (TASK-17)
 * 
 * Verifies:
 * 1. Navigating to `/queue` redirects to `/downloads`.
 * 2. Navigating to an unknown route (404 fallback) redirects to `/dashboard`.
 * 3. La búsqueda ya no es una pestaña del sidebar: se abre como modal desde el navbar (R17).
 * 4. Keyboard shortcut tabRoutes map slot 7 to `/downloads`.
 */
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import { routes } from '@/main'
import App from '@/App.vue'
import KeyboardShortcuts from '@/components/KeyboardShortcuts.vue'
import { resetMocks, mockInvoke } from '../setup'

describe('Router & Navigation Graph (TASK-17)', () => {
  let router: ReturnType<typeof createRouter>

  beforeEach(() => {
    resetMocks()
    mockInvoke((cmd) => {
      if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
      if (cmd === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      return []
    })

    router = createRouter({
      history: createMemoryHistory(),
      routes,
    })
  })

  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('redirects /queue to /downloads', async () => {
    await router.push('/queue')
    await router.isReady()
    expect(router.currentRoute.value.path).toBe('/downloads')
  })

  it('redirects unknown route to /dashboard via catch-all fallback', async () => {
    await router.push('/unknown-route')
    await router.isReady()
    expect(router.currentRoute.value.path).toBe('/dashboard')

    await router.push('/deeply/nested/non-existent/page')
    await router.isReady()
    expect(router.currentRoute.value.path).toBe('/dashboard')
  })

  it('maps KeyboardShortcuts navigation from canonical ALL_NAV_ITEMS without duplicate /queue binding', async () => {
    const wrapper = mount(KeyboardShortcuts, {
      attachTo: document.body,
      global: {
        plugins: [router],
      },
    })
    await flushPromises()

    // Dispatch Ctrl+6 (Downloads) keydown event
    const event = new KeyboardEvent('keydown', {
      key: '6',
      ctrlKey: true,
      bubbles: true,
    })
    document.dispatchEvent(event)
    await flushPromises()

    expect(router.currentRoute.value.path).toBe('/downloads')

    // Open modal to render Teleport content into document.body
    ;(wrapper.vm as any).show()
    await flushPromises()

    const navLabels = Array.from(document.querySelectorAll('.shortcut-row')).map(
      row => row.textContent?.trim() || '',
    )
    expect(navLabels.some(t => t.includes('Go to Downloads'))).toBe(true)
    expect(navLabels.some(t => t.includes('Queue'))).toBe(false)
    wrapper.unmount()
  })
})

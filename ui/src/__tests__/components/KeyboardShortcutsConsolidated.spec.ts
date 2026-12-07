import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import KeyboardShortcuts from '@/components/KeyboardShortcuts.vue'
import {
  closeShortcutsHelp,
  getRegisteredShortcuts,
} from '@/composables/useKeyboardShortcuts'

describe('KeyboardShortcuts Consolidated Composable (TASK-59)', () => {
  let router: any

  beforeEach(() => {
    closeShortcutsHelp()
    router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', component: { template: '<div>Home</div>' } },
        { path: '/library', component: { template: '<div>Library</div>' } },
        { path: '/downloads', component: { template: '<div>Downloads</div>' } },
        { path: '/metadata', component: { template: '<div>Metadata</div>' } },
        { path: '/lyrics', component: { template: '<div>Lyrics</div>' } },
        { path: '/accounts', component: { template: '<div>Accounts</div>' } },
        { path: '/migration', component: { template: '<div>Migration</div>' } },
        { path: '/settings', component: { template: '<div>Settings</div>' } },
      ],
    })
    document.body.innerHTML = ''
  })

  afterEach(() => {
    closeShortcutsHelp()
    document.body.innerHTML = ''
  })

  it('leaves Ctrl+K and Ctrl+F to their owners instead of swallowing them', async () => {
    const go = vi.spyOn(router, 'go').mockReturnValue(undefined)
    const wrapper = mount(KeyboardShortcuts, {
      attachTo: document.body,
      global: {
        plugins: [router],
      },
    })
    await flushPromises()

    // Ctrl+K is App's: registering it here would make this listener
    // preventDefault() first and App would bail on event.defaultPrevented.
    document.dispatchEvent(new KeyboardEvent('keydown', {
      key: 'k',
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    }))
    await flushPromises()
    const kEvent = new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true, cancelable: true })
    document.dispatchEvent(kEvent)
    expect(kEvent.defaultPrevented).toBe(false)
    expect(getRegisteredShortcuts().some(s => s.keys === 'Ctrl+K')).toBe(false)

    // Ctrl+F no longer advertises a "focus search" nobody implements.
    document.dispatchEvent(new KeyboardEvent('keydown', {
      key: 'f',
      ctrlKey: true,
      bubbles: true,
    }))
    await flushPromises()
    expect(getRegisteredShortcuts().some(s => s.keys === 'Ctrl+F')).toBe(false)

    // Ctrl+R now really reloads the current view.
    document.dispatchEvent(new KeyboardEvent('keydown', {
      key: 'r',
      ctrlKey: true,
      bubbles: true,
    }))
    await flushPromises()
    expect(go).toHaveBeenCalledWith(0)

    go.mockRestore()
    wrapper.unmount()
  })
})

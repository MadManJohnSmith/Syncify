import { afterEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, ref } from 'vue'
import { createMemoryHistory, createRouter } from 'vue-router'
import { flushPromises, mount } from '@vue/test-utils'
import { useDialog } from '@/composables/useToast'
import {
  normalizeMultilineText,
  normalizeNumber,
  normalizeText,
  useUnsavedChangesGuard,
} from '@/composables/useUnsavedChangesGuard'

function drainDialogs() {
  const { dialogQueue, resolveDialog } = useDialog()
  while (dialogQueue.value.length > 0) {
    resolveDialog(null)
  }
}

describe('useUnsavedChangesGuard', () => {
  afterEach(() => {
    drainDialogs()
  })

  it('normalizes text, multiline text, and numbers without false dirty mismatches', () => {
    expect(normalizeText(null)).toBe('')
    expect(normalizeText(undefined)).toBe('')
    expect(normalizeText('  Rock  ')).toBe('Rock')

    expect(normalizeMultilineText('line1\r\nline2\r\n')).toBe('line1\nline2')
    expect(normalizeMultilineText(null)).toBe('')

    expect(normalizeNumber(null)).toBeNull()
    expect(normalizeNumber(undefined)).toBeNull()
    expect(normalizeNumber('')).toBeNull()
    expect(normalizeNumber('   ')).toBeNull()
    expect(normalizeNumber('2024')).toBe(2024)
    expect(normalizeNumber(120)).toBe(120)
    expect(normalizeNumber(Number.NaN)).toBeNull()
  })

  it('passes through immediately without opening a dialog when clean', async () => {
    const dirty = ref(false)
    const { dialogQueue } = useDialog()

    let guard!: ReturnType<typeof useUnsavedChangesGuard>
    const Comp = defineComponent({
      setup() {
        guard = useUnsavedChangesGuard(dirty)
        return () => null
      },
    })

    const wrapper = mount(Comp)
    const result = await guard.confirmDiscard()
    expect(result).toBe(true)
    expect(dialogQueue.value).toHaveLength(0)
    wrapper.unmount()
  })

  it('prompts with warning styling and Discard/Keep editing labels when dirty', async () => {
    const dirty = ref(true)
    const { activeDialog, resolveDialog } = useDialog()

    let guard!: ReturnType<typeof useUnsavedChangesGuard>
    const Comp = defineComponent({
      setup() {
        guard = useUnsavedChangesGuard(dirty)
        return () => null
      },
    })

    const wrapper = mount(Comp)

    // Cancel ("Keep editing")
    const cancelPromise = guard.confirmDiscard()
    expect(activeDialog.value).toMatchObject({
      kind: 'confirm',
      variant: 'warning',
      confirmLabel: 'Discard changes',
      cancelLabel: 'Keep editing',
    })
    resolveDialog(null)
    expect(await cancelPromise).toBe(false)

    // Confirm ("Discard changes")
    const confirmPromise = guard.confirmDiscard()
    expect(activeDialog.value?.kind).toBe('confirm')
    resolveDialog('confirm')
    expect(await confirmPromise).toBe(true)

    wrapper.unmount()
  })

  it('attaches beforeunload only while dirty and removes it on clean or unmount', async () => {
    const addSpy = vi.spyOn(window, 'addEventListener')
    const removeSpy = vi.spyOn(window, 'removeEventListener')
    const dirty = ref(false)

    const Comp = defineComponent({
      setup() {
        useUnsavedChangesGuard(dirty)
        return () => null
      },
    })

    const wrapper = mount(Comp)
    expect(addSpy.mock.calls.filter(([evt]) => evt === 'beforeunload')).toHaveLength(0)

    dirty.value = true
    await flushPromises()
    expect(addSpy.mock.calls.filter(([evt]) => evt === 'beforeunload')).toHaveLength(1)

    const unloadEvent = new Event('beforeunload', { cancelable: true })
    window.dispatchEvent(unloadEvent)
    expect(unloadEvent.defaultPrevented).toBe(true)

    dirty.value = false
    await flushPromises()
    expect(removeSpy.mock.calls.filter(([evt]) => evt === 'beforeunload')).toHaveLength(1)

    dirty.value = true
    await flushPromises()
    wrapper.unmount()
    expect(removeSpy.mock.calls.filter(([evt]) => evt === 'beforeunload')).toHaveLength(2)

    addSpy.mockRestore()
    removeSpy.mockRestore()
  })

  it('intercepts Vue Router leave when dirty and allows clean route transitions immediately', async () => {
    const dirty = ref(false)
    const { activeDialog, dialogQueue, resolveDialog } = useDialog()

    const EditorView = defineComponent({
      setup() {
        useUnsavedChangesGuard(dirty)
        return () => null
      },
    })
    const OtherView = defineComponent({ setup: () => () => null })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/editor', component: EditorView },
        { path: '/other', component: OtherView },
      ],
    })

    await router.push('/editor')
    await router.isReady()

    const Host = defineComponent({ template: '<router-view />' })
    const wrapper = mount(Host, { global: { plugins: [router] } })
    await flushPromises()

    // Dirty navigation: cancel keeps user on /editor
    dirty.value = true
    const blockedNav = router.push('/other')
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog(null)
    await blockedNav
    expect(router.currentRoute.value.path).toBe('/editor')

    // Dirty navigation: confirm allows transition to /other
    const confirmedNav = router.push('/other')
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog('confirm')
    await confirmedNav
    expect(router.currentRoute.value.path).toBe('/other')

    // Clean navigation back and away: zero prompts
    dirty.value = false
    await router.push('/editor')
    await flushPromises()
    await router.push('/other')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(0)
    expect(router.currentRoute.value.path).toBe('/other')

    wrapper.unmount()
  })
})

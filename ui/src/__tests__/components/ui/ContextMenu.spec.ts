import { afterEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, nextTick, ref } from 'vue'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import type { MenuItem } from '@/actions/contextMenu'

let mounted: VueWrapper | null = null

afterEach(() => {
  mounted?.unmount()
  mounted = null
  document.body.innerHTML = ''
})

function mountHost(itemsFactory: (openModal: () => void, otherRef: () => HTMLButtonElement | null) => MenuItem[]) {
  const open = ref(false)
  const pos = ref({ x: 80, y: 80 })
  const modalOpen = ref(false)
  const triggerEl = ref<HTMLButtonElement | null>(null)
  const secondTriggerEl = ref<HTMLButtonElement | null>(null)
  const otherEl = ref<HTMLButtonElement | null>(null)

  const items = itemsFactory(
    () => { modalOpen.value = true },
    () => otherEl.value,
  )

  const Host = defineComponent({
    setup() {
      return () => h('div', { id: 'app' }, [
        h('button', {
          ref: triggerEl,
          type: 'button',
          'data-testid': 'trigger-btn',
          'aria-haspopup': 'menu',
          'aria-expanded': String(open.value),
          onClick: () => {
            pos.value = { x: 80, y: 80 }
            open.value = true
          },
        }, 'Open menu'),
        h('button', {
          ref: secondTriggerEl,
          type: 'button',
          'data-testid': 'second-trigger-btn',
          onClick: () => {
            pos.value = { x: 160, y: 120 }
            open.value = true
          },
        }, 'Second trigger'),
        h('button', {
          ref: otherEl,
          type: 'button',
          'data-testid': 'other-btn',
        }, 'Other control'),
        h(ContextMenu, {
          open: open.value,
          x: pos.value.x,
          y: pos.value.y,
          items,
          onClose: () => { open.value = false },
        }),
        h(BaseModal, {
          open: modalOpen.value,
          'onUpdate:open': (val: boolean) => { modalOpen.value = val },
          title: 'Action modal',
          cardTestid: 'action-modal-card',
        }, {
          default: () => h('button', {
            type: 'button',
            'data-testid': 'modal-primary-btn',
          }, 'Confirm'),
        }),
      ])
    },
  })

  mounted = mount(Host, { attachTo: document.body })
  return { wrapper: mounted, open, pos, modalOpen, triggerEl, secondTriggerEl, otherEl }
}

async function openFromTrigger(trigger: HTMLButtonElement) {
  trigger.focus()
  trigger.click()
  await flushPromises()
  await nextTick()
}

describe('ContextMenu focus return & keyboard navigation', () => {
  it('returns focus to the trigger when dismissed with Escape', async () => {
    const { open, triggerEl } = mountHost(() => [
      { id: 'first', label: 'First action', run: () => {} },
      { id: 'second', label: 'Second action', run: () => {} },
    ])

    await openFromTrigger(triggerEl.value!)
    const menu = document.body.querySelector<HTMLElement>('[data-testid="context-menu"]')!
    expect(menu).toBeTruthy()
    expect(document.activeElement).toBe(menu.querySelector('[data-testid="context-first"]'))

    const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
    document.activeElement!.dispatchEvent(esc)
    await flushPromises()
    await nextTick()

    expect(esc.defaultPrevented).toBe(true)
    expect(open.value).toBe(false)
    expect(document.activeElement).toBe(triggerEl.value)
  })

  it('returns focus to the trigger when Escape is handled via useEscapeLayer', async () => {
    const { open, triggerEl } = mountHost(() => [
      { id: 'first', label: 'First action', run: () => {} },
    ])

    await openFromTrigger(triggerEl.value!)
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await flushPromises()
    await nextTick()

    expect(open.value).toBe(false)
    expect(document.activeElement).toBe(triggerEl.value)
  })

  it('closes and restores focus to the trigger on Tab and Shift+Tab', async () => {
    const { open, triggerEl } = mountHost(() => [
      { id: 'first', label: 'First action', run: () => {} },
      { id: 'second', label: 'Second action', run: () => {} },
    ])

    await openFromTrigger(triggerEl.value!)
    const tab = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    document.activeElement!.dispatchEvent(tab)
    await flushPromises()
    await nextTick()

    expect(tab.defaultPrevented).toBe(true)
    expect(open.value).toBe(false)
    expect(document.activeElement).toBe(triggerEl.value)

    await openFromTrigger(triggerEl.value!)
    const shiftTab = new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true })
    document.activeElement!.dispatchEvent(shiftTab)
    await flushPromises()
    await nextTick()

    expect(shiftTab.defaultPrevented).toBe(true)
    expect(open.value).toBe(false)
    expect(document.activeElement).toBe(triggerEl.value)
  })

  it('returns focus to the trigger on in-place item activation', async () => {
    const ran = vi.fn()
    const { open, triggerEl } = mountHost(() => [
      { id: 'toggle', label: 'Toggle in place', run: ran },
    ])

    await openFromTrigger(triggerEl.value!)
    const item = document.body.querySelector<HTMLButtonElement>('[data-testid="context-toggle"]')!
    item.click()
    await flushPromises()
    await nextTick()

    expect(open.value).toBe(false)
    expect(ran).toHaveBeenCalledTimes(1)
    expect(document.activeElement).toBe(triggerEl.value)
  })

  it('does not override focus when item.run() moves focus to another element', async () => {
    const { triggerEl, otherEl } = mountHost((_openModal, getOther) => [
      {
        id: 'focus-other',
        label: 'Focus other control',
        run: () => { getOther()?.focus() },
      },
    ])

    await openFromTrigger(triggerEl.value!)
    document.body.querySelector<HTMLButtonElement>('[data-testid="context-focus-other"]')!.click()
    await flushPromises()
    await nextTick()

    expect(document.activeElement).toBe(otherEl.value)
  })

  it('hands off focus cleanly to BaseModal and returns to the original trigger when the modal closes', async () => {
    const { open, modalOpen, triggerEl } = mountHost((openModal) => [
      {
        id: 'open-modal',
        label: 'Open modal',
        run: openModal,
      },
    ])

    await openFromTrigger(triggerEl.value!)
    document.body.querySelector<HTMLButtonElement>('[data-testid="context-open-modal"]')!.click()
    await flushPromises()
    await nextTick()

    expect(open.value).toBe(false)
    expect(modalOpen.value).toBe(true)
    const modalCard = document.body.querySelector<HTMLElement>('[data-testid="action-modal-card"]')!
    expect(modalCard).toBeTruthy()
    expect(modalCard.contains(document.activeElement)).toBe(true)

    // Closing the modal restores focus back to the original context-menu trigger.
    modalOpen.value = false
    await flushPromises()
    await nextTick()

    expect(document.activeElement).toBe(triggerEl.value)
  })

  it('keeps focus on the clicked control on outside mousedown', async () => {
    const { open, triggerEl, otherEl } = mountHost(() => [
      { id: 'first', label: 'First action', run: () => {} },
    ])

    await openFromTrigger(triggerEl.value!)
    otherEl.value!.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }))
    otherEl.value!.focus()
    await flushPromises()
    await nextTick()

    expect(open.value).toBe(false)
    expect(document.activeElement).toBe(otherEl.value)
  })

  it('skips focus restoration on outside scroll, window blur, and unmount', async () => {
    const { open, triggerEl, otherEl, wrapper } = mountHost(() => [
      { id: 'first', label: 'First action', run: () => {} },
    ])

    // Outside scroll skips restoration
    await openFromTrigger(triggerEl.value!)
    otherEl.value!.focus()
    document.body.dispatchEvent(new Event('scroll', { bubbles: true }))
    await flushPromises()
    await nextTick()
    expect(open.value).toBe(false)
    expect(document.activeElement).toBe(otherEl.value)

    // Window blur skips restoration
    await openFromTrigger(triggerEl.value!)
    otherEl.value!.focus()
    window.dispatchEvent(new Event('blur'))
    await flushPromises()
    await nextTick()
    expect(open.value).toBe(false)
    expect(document.activeElement).toBe(otherEl.value)

    // Component unmount skips restoration
    await openFromTrigger(triggerEl.value!)
    otherEl.value!.focus()
    wrapper.unmount()
    mounted = null
    await flushPromises()
    expect(document.activeElement).not.toBe(triggerEl.value)
  })

  it('re-captures trigger when re-opening while already open if focus is outside the menu', async () => {
    const { pos, triggerEl, secondTriggerEl } = mountHost(() => [
      { id: 'first', label: 'First action', run: () => {} },
    ])

    await openFromTrigger(triggerEl.value!)

    // Reposition while focus is still inside the menu: keep original trigger.
    pos.value = { x: 100, y: 100 }
    await flushPromises()
    await nextTick()

    // Focus moves outside to secondTriggerEl and re-opens at new coordinates: re-capture.
    secondTriggerEl.value!.focus()
    pos.value = { x: 200, y: 140 }
    await flushPromises()
    await nextTick()

    document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await flushPromises()
    await nextTick()

    expect(document.activeElement).toBe(secondTriggerEl.value)
  })

  it('supports Home and End navigation in top-level menus and submenus', async () => {
    const { triggerEl } = mountHost(() => [
      { id: 'disabled-top', label: 'Disabled', disabled: true, run: () => {} },
      { id: 'one', label: 'One', run: () => {} },
      {
        id: 'parent',
        label: 'More',
        children: [
          { id: 'sub-one', label: 'Sub One', run: () => {} },
          { id: 'sub-two', label: 'Sub Two', run: () => {} },
          { id: 'sub-three', label: 'Sub Three', run: () => {} },
        ],
      },
      { id: 'last', label: 'Last', run: () => {} },
    ])

    await openFromTrigger(triggerEl.value!)
    const one = document.body.querySelector<HTMLElement>('[data-testid="context-one"]')!
    const parent = document.body.querySelector<HTMLElement>('[data-testid="context-parent"]')!
    const last = document.body.querySelector<HTMLElement>('[data-testid="context-last"]')!

    expect(document.activeElement).toBe(one)

    one.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }))
    expect(document.activeElement).toBe(last)

    last.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }))
    expect(document.activeElement).toBe(one)

    // Open submenu and test Home/End inside submenu
    one.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }))
    expect(document.activeElement).toBe(parent)

    parent.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    await flushPromises()
    await nextTick()

    const subOne = document.body.querySelector<HTMLElement>('[data-testid="context-sub-one"]')!
    const subThree = document.body.querySelector<HTMLElement>('[data-testid="context-sub-three"]')!
    expect(document.activeElement).toBe(subOne)

    subOne.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }))
    expect(document.activeElement).toBe(subThree)

    subThree.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }))
    expect(document.activeElement).toBe(subOne)
  })

  it('does not throw when the captured trigger is removed before closing', async () => {
    const { open, triggerEl } = mountHost(() => [
      { id: 'first', label: 'First action', run: () => {} },
    ])

    await openFromTrigger(triggerEl.value!)
    triggerEl.value!.remove()

    expect(() => {
      document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    }).not.toThrow()
    await flushPromises()
    await nextTick()
    expect(open.value).toBe(false)
  })
})

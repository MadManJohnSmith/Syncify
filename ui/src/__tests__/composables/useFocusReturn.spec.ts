import { afterEach, describe, expect, it } from 'vitest'
import { useFocusReturn } from '@/composables/useFocusReturn'

function makeButton(label: string): HTMLButtonElement {
  const btn = document.createElement('button')
  btn.type = 'button'
  btn.textContent = label
  document.body.appendChild(btn)
  return btn
}

describe('useFocusReturn', () => {
  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('captures document.activeElement and restores focus once', () => {
    const trigger = makeButton('Trigger')
    const other = makeButton('Other')
    trigger.focus()

    const focusReturn = useFocusReturn()
    expect(focusReturn.capture()).toBe(trigger)
    expect(focusReturn.peek()).toBe(trigger)

    other.focus()
    expect(document.activeElement).toBe(other)

    expect(focusReturn.restore()).toBe(true)
    expect(document.activeElement).toBe(trigger)
    expect(focusReturn.peek()).toBeNull()

    // Second restore is a no-op after consumption.
    other.focus()
    expect(focusReturn.restore()).toBe(false)
    expect(document.activeElement).toBe(other)
  })

  it('supports capturing an explicit target element', () => {
    const trigger = makeButton('Explicit trigger')
    const other = makeButton('Other')
    other.focus()

    const focusReturn = useFocusReturn()
    expect(focusReturn.capture(trigger)).toBe(trigger)
    expect(focusReturn.restore()).toBe(true)
    expect(document.activeElement).toBe(trigger)
  })

  it('safely skips restoration when the captured node is detached from the document', () => {
    const trigger = makeButton('Detached trigger')
    const other = makeButton('Other')
    trigger.focus()

    const focusReturn = useFocusReturn()
    focusReturn.capture()

    other.focus()
    trigger.remove()

    expect(() => focusReturn.restore()).not.toThrow()
    expect(focusReturn.restore()).toBe(false)
    expect(document.activeElement).toBe(other)
  })

  it('skips restoration when the captured element is disabled, inert, or non-focusable', () => {
    const disabledBtn = makeButton('Disabled')
    const other = makeButton('Other')
    disabledBtn.focus()

    const focusReturn = useFocusReturn()
    focusReturn.capture()
    disabledBtn.disabled = true
    other.focus()
    expect(focusReturn.restore()).toBe(false)
    expect(document.activeElement).toBe(other)

    const container = document.createElement('div')
    const inertBtn = document.createElement('button')
    inertBtn.type = 'button'
    container.appendChild(inertBtn)
    document.body.appendChild(container)
    inertBtn.focus()
    focusReturn.capture()
    container.setAttribute('inert', '')
    other.focus()
    expect(focusReturn.restore()).toBe(false)
    expect(document.activeElement).toBe(other)

    const span = document.createElement('span')
    document.body.appendChild(span)
    focusReturn.capture(span)
    expect(focusReturn.restore()).toBe(false)
    expect(document.activeElement).toBe(other)
  })

  it('discards the captured element when skip() is called', () => {
    const trigger = makeButton('Trigger')
    const other = makeButton('Other')
    trigger.focus()

    const focusReturn = useFocusReturn()
    focusReturn.capture()
    other.focus()

    focusReturn.skip()
    expect(focusReturn.peek()).toBeNull()
    expect(focusReturn.restore()).toBe(false)
    expect(document.activeElement).toBe(other)
  })
})

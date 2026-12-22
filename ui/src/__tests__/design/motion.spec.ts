/**
 * Elementos compartidos: una portada o un título viaja entre dos sitios con un
 * fantasma que nunca deja identificadores repetidos ni se queda en pantalla.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { glideElements, morphSharedElements, motionMs, rememberSharedOrigin, landSharedElement, rememberCoverOrigin } from '@/design/motion'

function rect(left: number, top: number, width: number, height: number): DOMRect {
  return { left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON: () => ({}) } as DOMRect
}

function place(el: HTMLElement, r: DOMRect) {
  el.getBoundingClientRect = () => r
}

describe('motion tokens', () => {
  afterEach(() => document.documentElement.style.removeProperty('--motion-shared'))

  it('reads durations in ms or s, and 0 when the token is missing', () => {
    expect(motionMs('--motion-shared')).toBe(0)
    document.documentElement.style.setProperty('--motion-shared', '420ms')
    expect(motionMs('--motion-shared')).toBe(420)
    document.documentElement.style.setProperty('--motion-shared', '0.3s')
    expect(motionMs('--motion-shared')).toBe(300)
  })
})

describe('morphSharedElements', () => {
  let finish: () => void
  const animate = vi.fn()

  beforeEach(() => {
    document.documentElement.style.setProperty('--motion-shared', '420ms')
    animate.mockReset()
    animate.mockImplementation(() => {
      let resolve!: () => void
      const finished = new Promise<void>((r) => { resolve = r })
      finish = resolve
      return { finished }
    })
    Element.prototype.animate = animate as unknown as Element['animate']
  })

  afterEach(() => {
    document.body.innerHTML = ''
    document.documentElement.style.removeProperty('--motion-shared')
    delete (Element.prototype as Partial<Element>).animate
  })

  function scene() {
    const source = document.createElement('div')
    source.setAttribute('data-shared-element', 'now-playing-cover')
    place(source, rect(20, 600, 36, 36))
    const layer = document.createElement('div')
    const target = document.createElement('div')
    target.setAttribute('data-shared-element', 'now-playing-cover')
    target.setAttribute('data-testid', 'fullscreen-cover-container')
    target.innerHTML = '<img data-testid="hd-cover-img" alt="">'
    place(target, rect(200, 100, 360, 360))
    layer.appendChild(target)
    document.body.append(source, layer)
    return { source, layer, target }
  }

  it('flies a ghost of the destination from the source and hides the destination meanwhile', async () => {
    const { layer, target } = scene()
    const done = morphSharedElements(layer, 'enter')

    const ghost = document.body.lastElementChild as HTMLElement
    expect(ghost.getAttribute('aria-hidden')).toBe('true')
    expect(ghost.querySelector('[data-testid]')).toBeNull()
    expect(ghost.hasAttribute('data-testid')).toBe(false)
    expect(target.style.visibility).toBe('hidden')
    const [frames] = animate.mock.calls[0]
    expect(frames[0].transform).toBe('translate(-180px, 500px) scale(0.1)')
    expect(frames[1].transform).toBe('translate(0px, 0px) scale(1)')

    finish()
    await done
    expect(document.body.contains(ghost)).toBe(false)
    expect(target.style.visibility).toBe('')
  })

  it('flies back to the source when the layer leaves', async () => {
    const { layer, source } = scene()
    const done = morphSharedElements(layer, 'leave')
    const [frames] = animate.mock.calls[0]
    expect(frames[1].transform).toBe('translate(-180px, 500px) scale(0.1)')
    expect(source.style.visibility).toBe('hidden')
    finish()
    await done
    expect(source.style.visibility).toBe('')
  })

  it('does nothing with reduced motion (token at 0)', async () => {
    document.documentElement.style.setProperty('--motion-shared', '0ms')
    const { layer, target } = scene()
    await morphSharedElements(layer, 'enter')
    expect(animate).not.toHaveBeenCalled()
    expect(target.style.visibility).toBe('')
  })

  it('skips a source that is not on screen', async () => {
    const { layer, source } = scene()
    place(source, rect(0, 0, 0, 0))
    await morphSharedElements(layer, 'enter')
    expect(animate).not.toHaveBeenCalled()
  })

  it('remembers a card before navigating and lands on the detail cover', async () => {
    const card = document.createElement('div')
    place(card, rect(40, 300, 160, 160))
    document.body.appendChild(card)
    rememberSharedOrigin('album-cover-5', card)
    card.remove()

    const cover = document.createElement('div')
    place(cover, rect(40, 80, 240, 240))
    document.body.appendChild(cover)
    const done = landSharedElement('album-cover-5', cover)
    expect(animate).toHaveBeenCalledTimes(1)
    finish()
    await done
    // Un segundo aterrizaje no tiene origen guardado.
    await landSharedElement('album-cover-5', cover)
    expect(animate).toHaveBeenCalledTimes(1)
  })
})

describe('rememberCoverOrigin', () => {
  afterEach(() => {
    document.body.innerHTML = ''
    document.documentElement.style.removeProperty('--motion-shared')
    delete (Element.prototype as Partial<Element>).animate
  })

  it('takes the cover inside the pressed card', async () => {
    document.documentElement.style.setProperty('--motion-shared', '420ms')
    const animate = vi.fn(() => ({ finished: Promise.resolve() }))
    Element.prototype.animate = animate as unknown as Element['animate']
    const card = document.createElement('button')
    const cover = document.createElement('div')
    cover.setAttribute('data-shared-cover', '')
    place(cover, rect(10, 10, 100, 100))
    card.appendChild(cover)
    document.body.appendChild(card)
    const event = new MouseEvent('click')
    Object.defineProperty(event, 'currentTarget', { value: card })
    rememberCoverOrigin('album-cover-9', event)

    const header = document.createElement('div')
    place(header, rect(300, 40, 200, 200))
    document.body.appendChild(header)
    await landSharedElement('album-cover-9', header)
    expect(animate).toHaveBeenCalledTimes(1)
  })
})

describe('glideElements', () => {
  afterEach(() => {
    document.documentElement.style.removeProperty('--motion-shared')
    delete (Element.prototype as Partial<Element>).animate
  })

  it('starts each element where the previous layout had it and ends in place', async () => {
    document.documentElement.style.setProperty('--motion-shared', '420ms')
    const animate = vi.fn()
    Element.prototype.animate = animate as unknown as Element['animate']
    const cover = document.createElement('div')
    place(cover, rect(100, 80, 400, 400))

    await glideElements([cover], Promise.resolve().then(() => place(cover, rect(40, 60, 100, 100))))

    const [[from, to]] = animate.mock.calls[0]
    expect(from.transform).toBe('translate(60px, 20px) scale(4)')
    expect(to.transform).toBe('none')
  })

  it('does nothing with reduced motion', async () => {
    const animate = vi.fn()
    Element.prototype.animate = animate as unknown as Element['animate']
    await glideElements([document.createElement('div')], Promise.resolve())
    expect(animate).not.toHaveBeenCalled()
  })
})

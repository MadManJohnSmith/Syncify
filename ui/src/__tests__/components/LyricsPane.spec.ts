import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import LyricsPane from '@/components/player/LyricsPane.vue'
import { buildLyricsDocument } from '@/utils/lyricsPresentation'
import { AUTO_SCROLL_RESUME_MS } from '@/composables/useLyricsAutoScroll'
import paneSource from '@/components/player/LyricsPane.vue?raw'

const ELRC = '[00:01.00]<00:01.00>Hel<00:01.40>lo <00:02.00>world\n[00:08.00]Second line\n[00:20.00]Third line'

function docOf(content: string, format = 'lrc', sync_level: string | null = 'word') {
  return buildLyricsDocument({ content, format: format as 'lrc', sync_level: sync_level as 'word' })
}

function mockReducedMotion(reduced: boolean) {
  Object.defineProperty(window, 'matchMedia', {
    configurable: true,
    writable: true,
    value: (query: string) => ({
      matches: reduced && query.includes('prefers-reduced-motion'),
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }),
  })
}

describe('LyricsPane (#793)', () => {
  beforeEach(() => mockReducedMotion(false))
  afterEach(() => {
    vi.useRealTimers()
    // @ts-expect-error jsdom no define matchMedia: se restaura el estado de origen.
    delete window.matchMedia
  })

  it('texto plano: estrofas legibles, sin líneas sincronizadas ni aspecto de volcado', () => {
    const wrapper = mount(LyricsPane, {
      props: { lyricsDocument: docOf('Verso uno\nverso dos\n\nCoro uno\ncoro dos', 'plain', 'none'), positionSec: 30 },
    })
    expect(wrapper.find('[data-testid="lyrics-plain"]').exists()).toBe(true)
    const stanzas = wrapper.findAll('[data-testid="lyrics-plain-stanza"]')
    expect(stanzas).toHaveLength(2)
    expect(stanzas[0].findAll('.lyrics-plain__line').map(l => l.text())).toEqual(['Verso uno', 'verso dos'])
    expect(wrapper.find('[data-testid="lyric-line-0"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="lyrics-resume-scroll"]').exists()).toBe(false)
  })

  it('por línea y por palabra usan la misma tipografía, también en compacto', () => {
    // jsdom resuelve la cascada con los estilos reales del componente.
    const css = document.createElement('style')
    css.textContent = paneSource.slice(paneSource.indexOf('<style scoped>') + 14, paneSource.lastIndexOf('</style>'))
    document.head.append(css)
    try {
      for (const compact of [false, true]) {
        const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 9, compact }, attachTo: document.body })
        const type = (index: number) => {
          const style = getComputedStyle(wrapper.get(`[data-testid="lyric-line-${index}"]`).element)
          return [style.fontSize, style.fontWeight, style.fontFamily, style.lineHeight]
        }
        expect(wrapper.get('[data-testid="lyric-line-0"]').classes()).toContain('lyrics-line--words')
        expect(wrapper.get('[data-testid="lyric-line-1"]').element.tagName).toBe('BUTTON')
        expect(type(0)[1]).toBe('700')
        expect(type(1)).toEqual(type(0))
        wrapper.unmount()
      }
    } finally {
      css.remove()
    }
  })

  it('línea sincronizada: estados por posición, gradiente de opacidad y clic para saltar', async () => {
    const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 9 } })
    const lines = [0, 1, 2].map(i => wrapper.get(`[data-testid="lyric-line-${i}"]`))
    expect(lines.map(l => l.attributes('data-state'))).toEqual(['past', 'active', 'upcoming'])
    expect(lines[1].attributes('aria-current')).toBe('true')
    expect(lines[1].attributes('style')).toContain('--lyric-opacity: 1')
    expect(lines[0].attributes('style')).not.toContain('--lyric-opacity: 1;')

    await lines[2].trigger('click')
    await lines[1].trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('seek')).toEqual([[20], [8]])
  })

  it('relleno por sílaba: la activa lleva su porcentaje y el clic en una palabra salta a su inicio', async () => {
    const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 1.2 } })
    const first = wrapper.get('[data-testid="lyric-word-0-0"]')
    expect(first.classes()).toContain('karaoke-word--active')
    expect(first.attributes('style')).toContain('--word-fill: 50%')
    expect(wrapper.get('[data-testid="lyric-word-0-1"]').classes()).toContain('karaoke-word--pending')

    await wrapper.get('[data-testid="lyric-word-0-2"]').trigger('click')
    expect(wrapper.emitted('seek')).toEqual([[2]])
  })

  it('pausa instrumental: puntos animados mientras dura, con avance', async () => {
    const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf('[00:20.00]Primera'), positionSec: 12 } })
    const brk = wrapper.get('[data-testid="lyrics-break"]')
    expect(brk.attributes('data-state')).toBe('active')
    expect(brk.attributes('aria-label')).toBe('Instrumental break')
    // 12/20 = 60 %: dos de tres puntos encendidos.
    expect(brk.findAll('.lyrics-break__dot.is-lit')).toHaveLength(2)

    await wrapper.setProps({ positionSec: 21 })
    expect(wrapper.get('[data-testid="lyrics-break"]').attributes('data-state')).toBe('past')
    expect(wrapper.get('[data-testid="lyric-line-0"]').attributes('data-state')).toBe('active')
  })

  it('movimiento reducido: el panel lo declara y la palabra activa no hace barrido', () => {
    mockReducedMotion(true)
    const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 1.2 } })
    expect(wrapper.get('[data-testid="lyrics-pane"]').attributes('data-reduced-motion')).toBe('true')
    expect(wrapper.get('[data-testid="lyric-word-0-0"]').attributes('style')).toContain('--word-fill: 100%')
  })

  it('sin preferencia de movimiento reducido el panel anima', () => {
    const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 1.2 } })
    expect(wrapper.get('[data-testid="lyrics-pane"]').attributes('data-reduced-motion')).toBe('false')
  })

  // ADR-0031. Letra inventada.
  describe('voces y coros', () => {
    const NS = 'xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"'
    const HEAD = `<head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/><ttm:agent type="group" xml:id="v3"/><syncify:credit xmlns:syncify="urn:syncify:lyrics" source="Unison" url="https://example.test/song/1" by="ana" byUrl="https://example.test/c/2"/></metadata></head>`
    const WORDS = `<tt ${NS}>${HEAD}<body><div><p begin="1" end="3" ttm:agent="v1"><span begin="1" end="2">Paper</span> <span begin="2" end="3">boats</span><span ttm:role="x-bg" begin="2" end="6"><span begin="2" end="4">drift</span> <span begin="4" end="6">on</span></span></p><p begin="4" end="5" ttm:agent="v2"><span begin="4" end="5">Tin</span></p><p begin="6" end="7" ttm:agent="v3"><span begin="6" end="7">We</span></p></div></body></tt>`
    const vocalDoc = (vocal_ttml: string) =>
      buildLyricsDocument({ content: ELRC, format: 'lrc', sync_level: 'word', vocal_ttml })

    it('cada voz lleva su lado y quien no ve la pantalla oye quién canta', () => {
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: vocalDoc(WORDS), positionSec: 1.5 } })
      const lines = [0, 1, 2].map(i => wrapper.get(`[data-testid="lyric-line-${i}"]`))
      expect(lines.map(l => l.attributes('data-voice'))).toEqual([undefined, 'other', 'group'])
      expect(lines.map(l => l.find('.sr-only').text())).toEqual(['Backing vocals:', 'Other singer:', 'Everyone:'])
    })

    it('los coros siguen su propio tiempo cuando su línea ya pasó', async () => {
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: vocalDoc(WORDS), positionSec: 1.5 } })
      const backing = wrapper.get('[data-testid="lyrics-backing"]')
      expect(backing.attributes('data-sounding')).toBe('false')
      expect(backing.find('.backing-word--active').exists()).toBe(false)

      await wrapper.setProps({ positionSec: 5 })
      expect(wrapper.get('[data-testid="lyric-line-0"]').attributes('data-state')).toBe('past')
      expect(backing.attributes('data-sounding')).toBe('true')
      const words = backing.findAll('.backing-word')
      expect(words[0].classes()).toContain('backing-word--sung')
      expect(words[1].classes()).toContain('backing-word--active')
      expect(words[1].attributes('style')).toContain('--word-fill: 50%')

      await backing.trigger('click')
      expect(wrapper.emitted('seek')).toEqual([[2]])
    })

    it('entre ticks el relleno de los coros avanza en el DOM', async () => {
      vi.useFakeTimers({ toFake: ['requestAnimationFrame', 'cancelAnimationFrame', 'performance'] })
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: vocalDoc(WORDS), positionSec: 5.1, playing: true } })
      vi.advanceTimersByTime(400)
      const fill = wrapper.get('.backing-word--active').element as HTMLElement
      expect(parseFloat(fill.style.getPropertyValue('--word-fill'))).toBeGreaterThan(60)
      wrapper.unmount()
    })

    it('con movimiento reducido los coros no hacen barrido', () => {
      mockReducedMotion(true)
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: vocalDoc(WORDS), positionSec: 5 } })
      expect(wrapper.get('.backing-word--active').attributes('style')).toContain('--word-fill: 100%')
    })

    it('por línea, los coros van dentro del botón de la línea sin anidar controles', async () => {
      const ttml = `<tt ${NS}><body><div><p begin="1" end="2">Paper boats<span ttm:role="x-bg">drift</span></p></div></body></tt>`
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: vocalDoc(ttml), positionSec: 1.5 } })
      expect(wrapper.get('[data-testid="lyrics-backing"]').element.tagName).toBe('SPAN')
      await wrapper.get('[data-testid="lyrics-backing"]').trigger('click')
      expect(wrapper.emitted('seek')).toEqual([[1]])
    })

    it('el crédito enlaza la letra y a quien la envió', async () => {
      const open = vi.spyOn(window, 'open').mockReturnValue(null)
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: vocalDoc(WORDS), positionSec: 1 } })
      const credit = wrapper.get('[data-testid="lyrics-credit"]')
      expect(credit.text().replace(/\s+/g, ' ')).toBe('Lyrics from Unison · submitted by ana')
      expect(credit.findAll('a').map(a => a.attributes('href'))).toEqual(['https://example.test/song/1', 'https://example.test/c/2'])
      await credit.get('a').trigger('click')
      expect(open).toHaveBeenCalledWith('https://example.test/song/1', '_blank', 'noopener,noreferrer')
      open.mockRestore()
    })

    it('una letra sin voces se pinta como siempre', () => {
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 1.2 } })
      expect(wrapper.find('[data-voice]').exists()).toBe(false)
      expect(wrapper.find('.sr-only').exists()).toBe(false)
      expect(wrapper.find('[data-testid="lyrics-backing"]').exists()).toBe(false)
      expect(wrapper.find('[data-testid="lyrics-credit"]').exists()).toBe(false)
    })
  })

  describe('auto-scroll', () => {
    function mountWithScrollSpy(reduced: boolean) {
      mockReducedMotion(reduced)
      const wrapper = mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 1.2 } })
      const scroller = wrapper.get('[data-testid="lyrics-scroll"]').element as HTMLElement
      const scrollTo = vi.fn()
      scroller.scrollTo = scrollTo as unknown as typeof scroller.scrollTo
      return { wrapper, scroller, scrollTo }
    }

    it('centra la línea activa con scroll suave y, con movimiento reducido, sin suavizado', async () => {
      const smooth = mountWithScrollSpy(false)
      await smooth.wrapper.setProps({ positionSec: 9 })
      expect(smooth.scrollTo).toHaveBeenLastCalledWith(expect.objectContaining({ behavior: 'smooth' }))

      const instant = mountWithScrollSpy(true)
      await instant.wrapper.setProps({ positionSec: 9 })
      expect(instant.scrollTo).toHaveBeenLastCalledWith(expect.objectContaining({ behavior: 'auto' }))
    })

    it('un gesto manual pausa el auto-scroll, muestra el botón y vuelve solo tras unos segundos', async () => {
      vi.useFakeTimers()
      const { wrapper, scroller, scrollTo } = mountWithScrollSpy(false)
      await nextTick()
      scrollTo.mockClear()

      await wrapper.get('[data-testid="lyrics-scroll"]').trigger('wheel')
      expect(wrapper.find('[data-testid="lyrics-resume-scroll"]').exists()).toBe(true)

      await wrapper.setProps({ positionSec: 9 })
      expect(scrollTo).not.toHaveBeenCalled() // pausado: no tira del usuario

      vi.advanceTimersByTime(AUTO_SCROLL_RESUME_MS + 10)
      await nextTick()
      expect(wrapper.find('[data-testid="lyrics-resume-scroll"]').exists()).toBe(false)
      expect(scrollTo).toHaveBeenCalledTimes(1) // vuelve a la línea actual
      expect(scroller).toBeTruthy()
    })

    it('el botón «volver a la línea actual» reanuda al instante', async () => {
      vi.useFakeTimers()
      const { wrapper, scrollTo } = mountWithScrollSpy(false)
      await wrapper.get('[data-testid="lyrics-scroll"]').trigger('touchmove')
      scrollTo.mockClear()

      await wrapper.get('[data-testid="lyrics-resume-scroll"]').trigger('click')
      expect(scrollTo).toHaveBeenCalledTimes(1)
      expect(wrapper.find('[data-testid="lyrics-resume-scroll"]').exists()).toBe(false)
    })

    it('pulsar una línea (saltar) no cuenta como gesto de scroll', async () => {
      const { wrapper } = mountWithScrollSpy(false)
      await wrapper.get('[data-testid="lyric-line-1"]').trigger('pointerdown')
      expect(wrapper.find('[data-testid="lyrics-resume-scroll"]').exists()).toBe(false)
      await wrapper.get('[data-testid="lyrics-scroll"]').trigger('pointerdown')
      expect(wrapper.find('[data-testid="lyrics-resume-scroll"]').exists()).toBe(true)
    })

    it('el contenedor de letras es enfocable por teclado y las teclas de scroll pausan el auto-scroll', async () => {
      const plain = mount(LyricsPane, {
        props: { lyricsDocument: docOf('Verso uno\n\nVerso dos', 'plain', 'none'), positionSec: 0 },
      })
      const plainScroller = plain.get('[data-testid="lyrics-scroll"]')
      expect(plainScroller.attributes('tabindex')).toBe('0')
      expect(plainScroller.attributes('role')).toBe('region')
      expect(plainScroller.attributes('aria-label')).toBe('Lyrics')

      const { wrapper } = mountWithScrollSpy(false)
      const syncedScroller = wrapper.get('[data-testid="lyrics-scroll"]')
      expect(syncedScroller.attributes('tabindex')).toBe('0')
      await syncedScroller.trigger('keydown', { key: 'ArrowDown' })
      expect(wrapper.find('[data-testid="lyrics-resume-scroll"]').exists()).toBe(true)
    })
  })
  // #823: entre ticks de posición el relleno avanza por frame sin re-renderizar.
  describe('interpolación por frame (#823)', () => {
    let now = 0
    let queue: Array<() => void> = []

    beforeEach(() => {
      now = 1000
      queue = []
      vi.spyOn(performance, 'now').mockImplementation(() => now)
      vi.stubGlobal('requestAnimationFrame', (cb: () => void) => {
        queue.push(cb)
        return queue.length
      })
      vi.stubGlobal('cancelAnimationFrame', () => {
        queue = []
      })
    })
    afterEach(() => {
      vi.restoreAllMocks()
      vi.unstubAllGlobals()
    })

    function runFrame(atMs: number) {
      now = atMs
      const pending = queue
      queue = []
      pending.forEach(cb => cb())
    }

    it('el relleno avanza entre ticks escribiendo --word-fill en el DOM, sin re-render', async () => {
      const wrapper = mount(LyricsPane, {
        props: { lyricsDocument: docOf(ELRC), positionSec: 1.0, playing: true },
      })
      const word = wrapper.get('[data-testid="lyric-word-0-0"]').element as HTMLElement
      expect(word.style.getPropertyValue('--word-fill')).toBe('0%')
      const renderedVnodeStyle = word.getAttribute('style')

      runFrame(1100) // +0.1 s: 1.0→1.4 = 25 %
      expect(word.style.getPropertyValue('--word-fill')).toBe('25%')
      runFrame(1200)
      expect(word.style.getPropertyValue('--word-fill')).toBe('50%')
      expect(renderedVnodeStyle).not.toBe(word.getAttribute('style'))
      // Sigue siendo el mismo nodo: no se volvió a montar la línea.
      expect(wrapper.get('[data-testid="lyric-word-0-0"]').element).toBe(word)
    })

    it('al cruzar a la palabra siguiente entre ticks cambian los estados', async () => {
      const wrapper = mount(LyricsPane, {
        props: { lyricsDocument: docOf(ELRC), positionSec: 1.3, playing: true },
      })
      runFrame(1200) // 1.5: «Hel» (1.0→1.4) cantada, «lo » activa
      await nextTick()
      expect(wrapper.get('[data-testid="lyric-word-0-0"]').classes()).toContain('karaoke-word--sung')
      expect(wrapper.get('[data-testid="lyric-word-0-1"]').classes()).toContain('karaoke-word--active')
    })

    // #850: parpadeo al gris al cambiar la palabra activa.
    it('en la frontera entre palabras la saliente queda cantada al 100 % en el mismo fotograma en que la entrante pasa a activa', async () => {
      const wrapper = mount(LyricsPane, {
        props: { lyricsDocument: docOf(ELRC), positionSec: 1.3, playing: true },
      })
      const out = () => wrapper.get('[data-testid="lyric-word-0-0"]')
      const inc = () => wrapper.get('[data-testid="lyric-word-0-1"]')

      runFrame(1099) // 1.399: «Hel» aún activa, casi llena
      await nextTick()
      expect(out().classes()).toContain('karaoke-word--active')
      expect(inc().classes()).toContain('karaoke-word--pending')

      runFrame(1100) // 1.400: la frontera
      await nextTick()
      // Mismo fotograma: saliente cantada (sin gradiente ni relleno parcial), entrante activa a 0 %.
      expect(out().classes()).toContain('karaoke-word--sung')
      expect(out().classes()).not.toContain('karaoke-word--active')
      expect(out().attributes('style') ?? '').not.toContain('--word-fill')
      expect(inc().classes()).toContain('karaoke-word--active')
      expect(inc().attributes('style')).toContain('--word-fill: 0%')
    })

    it('recorriendo la frontera fotograma a fotograma ninguna palabra cantada vuelve a un estado no cantado', async () => {
      const wrapper = mount(LyricsPane, {
        props: { lyricsDocument: docOf(ELRC), positionSec: 1.38, playing: true },
      })
      let sungBefore = false
      for (let ms = 1000; ms <= 1120; ms += 5) { // 1.38 → ~1.50 s en pasos de 5 ms
        runFrame(ms)
        await nextTick()
        const first = wrapper.get('[data-testid="lyric-word-0-0"]')
        const second = wrapper.get('[data-testid="lyric-word-0-1"]')
        if (sungBefore) expect(first.classes()).toContain('karaoke-word--sung')
        sungBefore = first.classes().includes('karaoke-word--sung')
        // Una palabra posterior nunca está activa mientras la anterior sigue sin cantar.
        if (second.classes().includes('karaoke-word--active')) {
          expect(first.classes()).toContain('karaoke-word--sung')
        }
        // Lo activo siempre lleva su relleno: nunca un fotograma sin variable.
        const active = wrapper.findAll('.karaoke-word--active')
        expect(active).toHaveLength(1)
        expect(active[0].attributes('style')).toMatch(/--word-fill: \d/)
      }
      expect(sungBefore).toBe(true)
    })

    it('los estilos de palabra no animan el color: el cambio activa→cantada es instantáneo', () => {
      const rule = /\.karaoke-word\s*\{([^}]*)\}/.exec(paneSource)
      expect(rule).not.toBeNull()
      const body = rule![1].replace(/\/\*[\s\S]*?\*\//g, '')
      expect(body).not.toMatch(/transition\s*:\s*(?!none)[^\s;]/)
    })

    it('un tick nuevo re-ancla: seek hacia atrás retrocede el relleno', async () => {
      const wrapper = mount(LyricsPane, {
        props: { lyricsDocument: docOf(ELRC), positionSec: 1.3, playing: true },
      })
      runFrame(1100) // 1.4 → palabra 1 activa
      await nextTick()
      await wrapper.setProps({ positionSec: 1.1 }) // seek hacia atrás
      const word = wrapper.get('[data-testid="lyric-word-0-0"]')
      expect(word.classes()).toContain('karaoke-word--active')
      expect(word.attributes('style')).toContain('--word-fill: 25%')
    })

    it('en pausa no hay bucle de frames y la posición queda anclada al tick', async () => {
      const wrapper = mount(LyricsPane, {
        props: { lyricsDocument: docOf(ELRC), positionSec: 1.2, playing: false },
      })
      expect(queue).toHaveLength(0)
      runFrame(5000)
      expect(wrapper.get('[data-testid="lyric-word-0-0"]').attributes('style')).toContain('--word-fill: 50%')

      await wrapper.setProps({ playing: true })
      expect(queue).toHaveLength(1)
      await wrapper.setProps({ playing: false })
      expect(queue).toHaveLength(0)
    })

    it('con movimiento reducido no se programa ningún frame', () => {
      mockReducedMotion(true)
      mount(LyricsPane, { props: { lyricsDocument: docOf(ELRC), positionSec: 1.2, playing: true } })
      expect(queue).toHaveLength(0)
    })

    it('al desmontar se cancela el bucle', () => {
      const wrapper = mount(LyricsPane, {
        props: { lyricsDocument: docOf(ELRC), positionSec: 1.2, playing: true },
      })
      expect(queue).toHaveLength(1)
      wrapper.unmount()
      expect(queue).toHaveLength(0)
    })
  })
})

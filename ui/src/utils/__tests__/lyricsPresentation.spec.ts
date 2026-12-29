import { describe, expect, it } from 'vitest'
import { parseLrc } from '../lrcParser'
import {
  buildLyricsDocument,
  buildLyricsItems,
  centeredScrollTop,
  findActiveItemIndex,
  findInstrumentalBreak,
  interpolatePosition,
  itemDistance,
  itemState,
  LYRIC_MIN_OPACITY,
  lyricOpacity,
  MAX_EXTRAPOLATION_SEC,
  splitPlainStanzas,
  wordFill,
  wordState,
  backingSpans,
  soundingBacking,
  voiceLabels,
} from '../lyricsPresentation'

const ELRC = '[00:12.00]<00:12.00>Hel<00:12.40>lo <00:13.00>world\n[00:20.00]Second line'

describe('buildLyricsDocument', () => {
  it('detecta la calidad real del contenido, no solo la etiqueta', () => {
    expect(buildLyricsDocument({ content: ELRC, format: 'lrc', sync_level: 'word' }).quality).toBe('word')
    expect(buildLyricsDocument({ content: ELRC, format: 'lrc', sync_level: 'syllable' }).quality).toBe('syllable')
    // Etiquetada como sílaba pero sin tiempos por segmento: no se inventa.
    expect(buildLyricsDocument({ content: '[00:01.00]a\n[00:02.00]b', format: 'lrc', sync_level: 'syllable' }).quality).toBe('line')
    expect(buildLyricsDocument({ content: '[00:01.00]a', format: 'lrc', sync_level: 'line' }).quality).toBe('line')
  })

  it('un TTML con tiempos se pinta sincronizado y uno sin tiempos como texto plano', () => {
    const timed = '<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="1.0s" end="2.0s"><span begin="1.0s" end="1.5s">A</span><span begin="1.5s" end="2.0s">b</span></p></div></body></tt>'
    expect(buildLyricsDocument({ content: timed, format: 'ttml', sync_level: 'syllable' }).quality).toBe('syllable')
    const untimed = '<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p>Hola</p></div></body></tt>'
    const doc = buildLyricsDocument({ content: untimed, format: 'ttml', sync_level: 'none' })
    expect(doc).toMatchObject({ quality: 'plain', plainText: 'Hola', lines: [] })
  })

  it('texto plano: quita metadatos LRC y vacío es none', () => {
    const doc = buildLyricsDocument({ content: '[ar:Artista]\n[ti:Título]\nPrimera\nSegunda\n\nTercera', format: 'plain', sync_level: 'none' })
    expect(doc.quality).toBe('plain')
    expect(doc.plainText).toBe('Primera\nSegunda\n\nTercera')
    expect(buildLyricsDocument({ content: '   ', format: 'plain', sync_level: 'none' }).quality).toBe('none')
    expect(buildLyricsDocument(null).quality).toBe('none')
  })
})

describe('splitPlainStanzas', () => {
  it('agrupa por estrofas y descarta líneas vacías', () => {
    expect(splitPlainStanzas('a\nb\n\n\n c \n\nd')).toEqual([['a', 'b'], [' c'], ['d']])
    expect(splitPlainStanzas('')).toEqual([])
  })
})

describe('línea activa según el tiempo', () => {
  const items = buildLyricsItems(parseLrc('[00:01.00]uno\n[00:04.50]dos\n[00:10.00]tres'))

  it('es la última línea que ya empezó y -1 antes de la primera', () => {
    expect(findActiveItemIndex(items, 0)).toBe(-1)
    expect(findActiveItemIndex(items, 1)).toBe(0)
    expect(findActiveItemIndex(items, 4.49)).toBe(0)
    expect(findActiveItemIndex(items, 4.5)).toBe(1)
    expect(findActiveItemIndex(items, 999)).toBe(2)
  })

  it('el estado y la distancia alimentan el gradiente de opacidad', () => {
    expect([0, 1, 2].map(i => itemState(i, 1))).toEqual(['past', 'active', 'upcoming'])
    expect([0, 1, 2].map(i => itemDistance(i, 1))).toEqual([1, 0, 1])
    // Antes de la primera línea todo es futuro y la primera es la más cercana.
    expect([0, 1, 2].map(i => itemDistance(i, -1))).toEqual([1, 2, 3])
  })
})

describe('lyricOpacity', () => {
  it('1 en la activa, decrece con la distancia y respeta un suelo legible', () => {
    expect(lyricOpacity(0)).toBe(1)
    const values = [0, 1, 2, 3, 4, 5, 8, 20].map(lyricOpacity)
    values.slice(1).forEach((value, i) => expect(value).toBeLessThanOrEqual(values[i]))
    expect(values[1]).toBeLessThan(1)
    expect(lyricOpacity(1000)).toBe(LYRIC_MIN_OPACITY)
  })
})

describe('relleno por sílaba o palabra en un instante dado', () => {
  const words = parseLrc(ELRC)[0].words // Hel 12.0 · lo 12.4 · world 13.0
  const nextLine = 20

  it('estado de cada palabra: cantada, activa o pendiente', () => {
    expect([0, 1, 2].map(i => wordState(words, i, 12.2))).toEqual(['active', 'pending', 'pending'])
    expect([0, 1, 2].map(i => wordState(words, i, 12.5))).toEqual(['sung', 'active', 'pending'])
    expect([0, 1, 2].map(i => wordState(words, i, 11))).toEqual(['pending', 'pending', 'pending'])
  })

  it('porcentaje de la palabra activa hasta el inicio de la siguiente', () => {
    expect(wordFill(words, 0, 12.2, nextLine)).toBe(50) // 12.0→12.4
    expect(wordFill(words, 0, 12.4, nextLine)).toBe(100)
    expect(wordFill(words, 1, 12.2, nextLine)).toBe(0)
  })

  it('la última palabra acaba donde empieza la siguiente línea; sin dato se pinta entera', () => {
    expect(wordFill(words, 2, 16.5, nextLine)).toBe(50) // 13→20
    expect(wordFill(words, 2, 13.5, null)).toBe(100)
  })

  it('usa el fin explícito de la sílaba (TTML) en vez de la siguiente', () => {
    const syllables = [
      { startSec: 1, endSec: 1.5, text: 'A' },
      { startSec: 2, endSec: 3, text: 'b' },
    ]
    expect(wordFill(syllables, 0, 1.25, null)).toBe(50) // 1→1.5, no 1→2
    expect(wordFill(syllables, 0, 1.75, null)).toBe(100)
  })

  it('con movimiento reducido no hay barrido: la palabra pasa de 0 a 100', () => {
    expect(wordFill(words, 0, 12.2, nextLine, true)).toBe(100)
    expect(wordFill(words, 1, 12.2, nextLine, true)).toBe(0)
  })
})

// #823: la posición llega por tick unas pocas veces por segundo; entre ticks el
// relleno se interpola con el reloj local y se ancla al tick real.
describe('interpolación de la posición entre ticks (#823)', () => {
  const words = parseLrc(ELRC)[0].words // Hel 12.0 · lo 12.4 · world 13.0
  const anchor = { positionSec: 12, atMs: 1000 }

  it('avanza con el tiempo local transcurrido desde el último tick', () => {
    expect(interpolatePosition(anchor, 1000, true)).toBe(12)
    expect(interpolatePosition(anchor, 1100, true)).toBeCloseTo(12.1, 6)
    expect(interpolatePosition(anchor, 1300, true)).toBeCloseTo(12.3, 6)
  })

  it('respeta la velocidad de reproducción y descarta valores no válidos', () => {
    expect(interpolatePosition(anchor, 1200, true, 1.5)).toBeCloseTo(12.3, 6)
    expect(interpolatePosition(anchor, 1200, true, 0)).toBeCloseTo(12.2, 6)
    expect(interpolatePosition(anchor, 1200, true, Number.NaN)).toBeCloseTo(12.2, 6)
  })

  it('en pausa se queda en el tick real, pase el tiempo que pase', () => {
    expect(interpolatePosition(anchor, 5000, false)).toBe(12)
  })

  it('un reloj que retrocede no mueve la posición hacia atrás del tick', () => {
    expect(interpolatePosition(anchor, 900, true)).toBe(12)
  })

  it('no extrapola indefinidamente si los ticks se paran', () => {
    expect(interpolatePosition(anchor, 60_000, true)).toBeCloseTo(12 + MAX_EXTRAPOLATION_SEC, 6)
  })

  it('no pasa del final de la pista', () => {
    expect(interpolatePosition({ positionSec: 229.9, atMs: 0 }, 500, true, 1, 230)).toBe(230)
  })

  it('seek hacia atrás: el tick nuevo re-ancla y el relleno retrocede', () => {
    const before = interpolatePosition(anchor, 1300, true) // 12.3
    const afterSeek = interpolatePosition({ positionSec: 5, atMs: 1300 }, 1400, true)
    expect(afterSeek).toBeCloseTo(5.1, 6)
    expect(afterSeek).toBeLessThan(before)
    expect(wordFill(words, 0, afterSeek, 20, false, 2)).toBe(0)
  })

  it('el relleno crece de forma continua entre ticks, con decimales', () => {
    const fills = [1000, 1040, 1080, 1120, 1160].map(t =>
      wordFill(words, 0, interpolatePosition(anchor, t, true), 20, false, 2),
    )
    // 12.0→12.4: 10 % cada 40 ms; sin decimales saltaría de entero en entero.
    expect(fills).toEqual([0, 10, 20, 30, 40])
    expect(wordFill(words, 0, 12.0123, 20, false, 2)).toBe(3.07)
    expect(wordFill(words, 0, 12.0123, 20)).toBe(3)
  })

  it('al final de la sílaba el relleno se queda en 100 y no se pasa', () => {
    const atEnd = interpolatePosition(anchor, 1400, true) // 12.4
    expect(wordFill(words, 0, atEnd, 20, false, 2)).toBe(100)
    expect(wordFill(words, 0, interpolatePosition(anchor, 1700, true), 20, false, 2)).toBe(100)
    expect(wordState(words, 0, 12.5)).toBe('sung')
  })
})

describe('pausa instrumental', () => {
  it('intro larga, hueco entre líneas con fin conocido y línea LRC vacía generan una pausa', () => {
    const intro = buildLyricsItems(parseLrc('[00:12.00]primera'))
    expect(intro.map(i => i.kind)).toEqual(['break', 'line'])
    expect(intro[0]).toMatchObject({ startSec: 0, endSec: 12 })

    const blank = buildLyricsItems(parseLrc('[00:01.00]uno\n[00:05.00]\n[00:25.00]dos'))
    expect(blank.map(i => i.kind)).toEqual(['line', 'break', 'line'])
    expect(blank[1]).toMatchObject({ startSec: 5, endSec: 25 })

    const timed = buildLyricsItems([
      { timeSec: 1, label: '', text: 'a', words: [], endSec: 4 },
      { timeSec: 30, label: '', text: 'b', words: [] },
    ])
    expect(timed.map(i => i.kind)).toEqual(['line', 'break', 'line'])
    expect(timed[1]).toMatchObject({ startSec: 4, endSec: 30 })
  })

  it('la línea «…» del motor se pinta como pausa y la última palabra acaba donde empieza', () => {
    const items = buildLyricsItems(
      parseLrc('[00:10.00]<00:10.00>hold <00:10.50>on<00:12.00>\n[00:12.00]…\n[00:30.00]<00:30.00>again'),
    )
    expect(items.map(i => i.kind)).toEqual(['break', 'line', 'break', 'line'])
    expect(items[2]).toMatchObject({ startSec: 12, endSec: 30 })
    const line = items[1]
    if (line.kind !== 'line') throw new Error('se esperaba una línea')
    expect(wordFill(line.line.words, 1, 11.25, 30)).toBe(50)
    expect(wordFill(line.line.words, 1, 12, 30)).toBe(100)

    // Sin fin conocido la pausa sigue ahí, y la palabra se llena hasta ella.
    const guessed = buildLyricsItems(parseLrc('[00:10.00]<00:10.00>hold\n[00:11.00]…\n[00:30.00]again'))
    expect(guessed[2]).toMatchObject({ kind: 'break', startSec: 11, endSec: 30 })
  })

  it('un silencio corto no genera pausa y las líneas vacías no se pintan', () => {
    const items = buildLyricsItems(parseLrc('[00:01.00]uno\n[00:02.00]\n[00:04.00]dos'))
    expect(items.map(i => i.kind)).toEqual(['line', 'line'])
  })

  it('findInstrumentalBreak da el avance 0–1 mientras dura y null cuando suena una línea', () => {
    const items = buildLyricsItems(parseLrc('[00:20.00]primera'))
    expect(findInstrumentalBreak(items, 5)).toMatchObject({ progress: 0.25 })
    expect(findInstrumentalBreak(items, 0)).toMatchObject({ progress: 0 })
    expect(findInstrumentalBreak(items, 20)).toBeNull()
    expect(findInstrumentalBreak(items, 45)).toBeNull()
  })

  it('durante la pausa la línea anterior pasa a pasada', () => {
    const items = buildLyricsItems(parseLrc('[00:01.00]uno\n[00:05.00]\n[00:25.00]dos'))
    const idx = findActiveItemIndex(items, 10)
    expect(items[idx].kind).toBe('break')
    expect(itemState(0, idx)).toBe('past')
  })
})

describe('centeredScrollTop', () => {
  it('deja el elemento en el centro y no baja de 0', () => {
    expect(centeredScrollTop({ scrollTop: 100, containerTop: 50, containerHeight: 400, elementTop: 450, elementHeight: 40 })).toBe(320)
    expect(centeredScrollTop({ scrollTop: 0, containerTop: 0, containerHeight: 400, elementTop: 10, elementHeight: 20 })).toBe(0)
  })
})

// ADR-0031. Letra inventada.
describe('letra con voces', () => {
  const NS = 'xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"'
  const credit = '<syncify:credit xmlns:syncify="urn:syncify:lyrics" source="Unison" url="https://example.test/song/1"/>'
  const lrc = { content: '[00:01.00]Paper boats\n[00:03.00]Tin stars', format: 'lrc' as const, sync_level: 'line' as const }
  const duet = `<tt ${NS}><head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/>${credit}</metadata></head><body><div><p begin="1" end="2" ttm:agent="v1">Paper boats<span ttm:role="x-bg" begin="1.5" end="4">drift</span></p><p begin="3" end="5" ttm:agent="v2">Tin stars</p><p begin="20" end="21" ttm:agent="v2">Home</p></div></body></tt>`

  it('las líneas salen del TTML si distingue voces', () => {
    const doc = buildLyricsDocument({ ...lrc, vocal_ttml: duet })
    expect(doc.quality).toBe('line')
    expect(doc.lines.map(l => l.voice)).toEqual([undefined, 'other', 'other'])
    expect(doc.credit).toEqual({ source: 'Unison', url: 'https://example.test/song/1' })
  })

  it('un TTML sin voces o roto deja la letra como siempre; solo aporta el crédito', () => {
    const plain = buildLyricsDocument(lrc)
    const solo = `<tt ${NS}><head><metadata>${credit}</metadata></head><body><div><p begin="1">Otra</p></div></body></tt>`
    expect(buildLyricsDocument({ ...lrc, vocal_ttml: solo })).toEqual({ ...plain, credit: { source: 'Unison', url: 'https://example.test/song/1' } })
    expect(buildLyricsDocument({ ...lrc, vocal_ttml: '<tt><p' })).toEqual(plain)
    expect(buildLyricsDocument({ ...lrc, vocal_ttml: null })).toEqual(plain)
  })

  it('los coros suenan a su tiempo, también tras empezar la línea siguiente, y retrasan la pausa', () => {
    const items = buildLyricsItems(buildLyricsDocument({ ...lrc, vocal_ttml: duet }).lines)
    const spans = backingSpans(items)
    const sounding = (sec: number) => soundingBacking(spans, sec).map(s => s.itemIndex)
    expect([1.2, 1.5, 3.5, 4].map(sounding)).toEqual([[], [0], [0], []])
    expect(items.map(i => i.kind)).toEqual(['line', 'line', 'break', 'line'])

    const open = [{ timeSec: 1, label: '', text: 'a', words: [], backing: { startSec: 2, text: 'b', words: [] } }]
    expect(soundingBacking(backingSpans(buildLyricsItems(open)), 99)).toHaveLength(1)
  })

  it('nombra al cantante solo cuando cambia', () => {
    const line = (timeSec: number, voice?: 'other' | 'group') => ({ timeSec, label: '', text: 'x', words: [], voice })
    const labels = voiceLabels(buildLyricsItems([line(1), line(2, 'other'), line(3, 'other'), line(4, 'group'), line(5)]))
    expect(labels).toEqual(['', 'Other singer', '', 'Everyone', 'First singer'])
  })
})

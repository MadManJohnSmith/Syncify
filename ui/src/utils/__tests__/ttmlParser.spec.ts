import { describe, expect, it } from 'vitest'
import { isTtmlDocument, lineWithBacking, parseTtml, parseTtmlTime, ttmlCredit, ttmlPlainText } from '../ttmlParser'

const TTML = `<?xml version="1.0" encoding="UTF-8"?>
<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
  <body><div>
    <p begin="00:12.000" end="00:15.500"><span begin="00:12.000" end="00:12.800">Hel</span><span begin="00:12.800" end="00:13.400">lo</span> <span begin="00:13.600" end="00:15.500">world</span></p>
    <p begin="00:20.000" end="00:22.000">Line only</p>
  </div></body>
</tt>`

describe('parseTtmlTime', () => {
  it('acepta reloj, offset y número desnudo', () => {
    expect(parseTtmlTime('1:02.5')).toBe(62.5)
    expect(parseTtmlTime('01:02:03.25')).toBe(3723.25)
    expect(parseTtmlTime('12.5s')).toBe(12.5)
    expect(parseTtmlTime('250ms')).toBe(0.25)
    expect(parseTtmlTime('7')).toBe(7)
    expect(parseTtmlTime('')).toBeNull()
    expect(parseTtmlTime('abc')).toBeNull()
  })
})

describe('parseTtml', () => {
  it('conserva el tiempo de cada sílaba y el fin de línea', () => {
    const lines = parseTtml(TTML)
    expect(lines).toHaveLength(2)
    expect(lines[0]).toMatchObject({ timeSec: 12, endSec: 15.5, text: 'Hello world' })
    expect(lines[0].words).toEqual([
      { startSec: 12, endSec: 12.8, text: 'Hel' },
      { startSec: 12.8, endSec: 13.4, text: 'lo ' },
      { startSec: 13.6, endSec: 15.5, text: 'world' },
    ])
  })

  it('una línea sin spans queda a nivel de línea', () => {
    const line = parseTtml(TTML)[1]
    expect(line).toMatchObject({ timeSec: 20, endSec: 22, text: 'Line only', words: [] })
  })

  it('ignora traducciones y transliteraciones', () => {
    const xml = `<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div>
      <p begin="1.0s"><span begin="1.0s" end="2.0s">Hola</span><span ttm:role="x-translation">Hello</span></p></div></body></tt>`
    expect(parseTtml(xml)[0].text).toBe('Hola')
  })

  it('un TTML sin tiempos o inválido no produce líneas', () => {
    expect(parseTtml('<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p>Solo texto</p></div></body></tt>')).toEqual([])
    expect(parseTtml('<tt><p')).toEqual([])
    expect(parseTtml('')).toEqual([])
  })
})

describe('isTtmlDocument / ttmlPlainText', () => {
  it('reconoce TTML y no LRC', () => {
    expect(isTtmlDocument(TTML)).toBe(true)
    expect(isTtmlDocument('[00:01.00]hola')).toBe(false)
  })

  it('extrae el texto de un TTML sin tiempos, con una línea por párrafo y estrofas por div', () => {
    const xml = `<tt xmlns="http://www.w3.org/ns/ttml"><body>
      <div><p>Uno</p><p>Dos</p></div><div><p>Tres</p></div></body></tt>`
    expect(ttmlPlainText(xml)).toBe('Uno\nDos\n\nTres')
  })
})

// ADR-0030. Letra inventada.
describe('voces y coros', () => {
  const head = '<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">'
  const agents = `<head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/>
    <ttm:agent type="group" xml:id="v1000"/></metadata></head>`
  const doc = (body: string, meta = agents) => `${head}${meta}<body><div>${body}</div></body></tt>`

  it('el primer cantante no se marca, los demás sí, y el grupo va aparte', () => {
    const lines = parseTtml(doc(`
      <p begin="1" end="2" ttm:agent="v2">Tin stars</p>
      <p begin="3" end="4" ttm:agent="v1">Paper boats</p>
      <p begin="5" end="6" ttm:agent="v1000">We float</p>`))
    // Manda el orden de la cabecera, no quién canta antes.
    expect(lines.map(l => l.voice)).toEqual(['other', undefined, 'group'])
  })

  it('con una sola voz no marca ninguna línea', () => {
    const lines = parseTtml(doc('<p begin="1" ttm:agent="v2">Tin stars</p><p begin="3" ttm:agent="v2">We float</p>'))
    expect(lines.map(l => l.voice)).toEqual([undefined, undefined])
  })

  it('los coros conservan su tiempo y no entran en la línea; traducción y romanización se descartan', () => {
    const [line] = parseTtml(doc(`<p begin="10" end="12" ttm:agent="v1"><span begin="10" end="11">Paper</span> <span begin="11" end="12">boats</span><span ttm:role="x-bg" begin="11.5" end="13"><span begin="11.5" end="12">(drift</span> <span begin="12" end="13">on)</span><span ttm:role="x-translation" xml:lang="es">a la deriva</span></span><span ttm:role="x-translation" xml:lang="es">Barcos</span><span ttm:role="x-roman">peipa</span></p>`))
    expect(line.text).toBe('Paper boats')
    expect(line.words.map(w => w.text)).toEqual(['Paper ', 'boats'])
    expect(line.backing).toEqual({
      startSec: 11.5,
      endSec: 13,
      text: 'drift on',
      words: [
        { startSec: 11.5, endSec: 12, text: 'drift ' },
        { startSec: 12, endSec: 13, text: 'on' },
      ],
    })
    expect(lineWithBacking(line)).toBe('Paper boats (drift on)')
  })

  it('una línea solo de coros empieza cuando empiezan ellos', () => {
    const [line] = parseTtml(doc('<p><span ttm:role="x-bg" begin="7" end="8">ooh</span></p>'))
    expect(line).toMatchObject({ timeSec: 7, text: '', backing: { text: 'ooh', startSec: 7 } })
  })

  it('rechaza un DTD y un documento enorme', () => {
    const entity = `<!DOCTYPE tt [<!ENTITY e "boom">]>${doc('<p begin="1">&e;</p>')}`
    expect(parseTtml(entity)).toEqual([])
    expect(parseTtml(doc(`<p begin="1">${'a'.repeat(2 * 1024 * 1024)}</p>`))).toEqual([])
  })

  it('lee el crédito de Syncify y solo enlaces https', () => {
    const credit = (attributes: string) =>
      doc('<p begin="1">a</p>', `<head><metadata><syncify:credit xmlns:syncify="urn:syncify:lyrics" ${attributes}/></metadata></head>`)
    expect(ttmlCredit(credit('source="Unison" url="https://example.test/song/1" by="ana" byUrl="https://example.test/c/2"'))).toEqual({
      source: 'Unison', url: 'https://example.test/song/1', by: 'ana', byUrl: 'https://example.test/c/2',
    })
    expect(ttmlCredit(credit('source="Unison" url="javascript:alert(1)"'))).toBeNull()
    expect(ttmlCredit(credit('source="U" url="https://a.test" by="ana" byUrl="http://a.test"'))).toEqual({ source: 'U', url: 'https://a.test', by: 'ana' })
    expect(ttmlCredit(doc('<p begin="1">a</p>'))).toBeNull()
  })
})

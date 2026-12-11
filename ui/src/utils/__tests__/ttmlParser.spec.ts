import { describe, expect, it } from 'vitest'
import { isTtmlDocument, parseTtml, parseTtmlTime, ttmlPlainText } from '../ttmlParser'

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

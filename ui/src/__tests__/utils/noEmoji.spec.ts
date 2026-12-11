// #752: ningún emoji en ui/src. Iconos: `material-symbols-outlined`.
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'

const SRC = resolve(__dirname, '../..')

// Pictogramas desde U+2600 (las flechas como U+2194 son texto), los que se
// pintan como emoji por defecto, banderas, keycap, el selector de emoji y las
// marcas de verificación y aspa.
const EMOJI =
  /\p{Emoji_Presentation}|(?![\u0000-\u25FF])\p{Extended_Pictographic}|[\p{Regional_Indicator}\u20E3\uFE0F\u2713-\u2718]/u

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap(name => {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) return sources(path)
    return /\.(vue|ts|js|css|json|html|svg)$/.test(name) ? [path] : []
  })
}

describe('sin emojis en ui/src (#752)', () => {
  it('ningún fichero contiene un emoji', () => {
    const offenders = sources(SRC).flatMap(file =>
      readFileSync(file, 'utf8')
        .split('\n')
        .flatMap((line, i) => (EMOJI.test(line) ? [`${relative(SRC, file)}:${i + 1}: ${line.trim()}`] : []))
    )
    expect(offenders).toEqual([])
  })
})

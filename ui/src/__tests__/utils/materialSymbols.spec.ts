import { describe, it, expect } from 'vitest'
import fs from 'node:fs'
import path from 'node:path'
import ligatures from '../fixtures/material-symbols-ligatures.json'

/**
 * #491: la fuente Material Symbols va vendorizada (`ui/public/fonts/`). Un
 * nombre sin ligadura en esa fuente se pinta como texto (salía «SIDE_PANE»
 * en Library). Esta puerta cruza los nombres estáticos usados en las vistas
 * con las ligaduras de la fuente; el fixture se regenera con fontTools si la
 * fuente cambia.
 */
const SRC = path.resolve(__dirname, '../..')
const STATIC_ICON = /class="[^"]*material-symbols-outlined[^"]*"[^>]*>\s*([a-z0-9_]+)\s*</g

function vueFiles(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap(entry => {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) return entry.name === '__tests__' ? [] : vueFiles(full)
    return entry.name.endsWith('.vue') ? [full] : []
  })
}

describe('Material Symbols vendorizada', () => {
  it('tiene ligadura para cada icono estático usado en las vistas', () => {
    const available = new Set<string>(ligatures.names)
    const missing: string[] = []
    let seen = 0
    for (const file of vueFiles(SRC)) {
      const source = fs.readFileSync(file, 'utf8')
      for (const match of source.matchAll(STATIC_ICON)) {
        seen++
        if (!available.has(match[1])) missing.push(`${path.relative(SRC, file)}: ${match[1]}`)
      }
    }
    expect(seen).toBeGreaterThan(100)
    expect(missing).toEqual([])
  })
})

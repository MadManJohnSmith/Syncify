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
// #553: el nombre también se elige en una expresión (`{{ busy ? 'progress_activity' : 'folder_search' }}`).
// Cada rama de la expresión (la expresión entera, o lo que sigue a `?` o `:`)
// es un icono que la fuente tiene que poder pintar; los literales de una
// comparación (`status === 'success'`) no lo son.
const EXPRESSION_ICON = /class="[^"]*material-symbols-outlined[^"]*"[^>]*>\s*\{\{([^}]*)\}\}\s*</g
const ICON_LITERAL = /(?:^|[?:])\s*'([a-z0-9_]+)'/g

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
      for (const expression of source.matchAll(EXPRESSION_ICON)) {
        for (const literal of expression[1].matchAll(ICON_LITERAL)) {
          seen++
          if (!available.has(literal[1])) missing.push(`${path.relative(SRC, file)}: ${literal[1]}`)
        }
      }
    }
    expect(seen).toBeGreaterThan(100)
    expect(missing).toEqual([])
  })

  it('mantiene material-symbols-outlined junto a material-symbols-filled e icon-active', () => {
    const violations: string[] = []
    const tagRe = /<[a-zA-Z][\w-]*(?:\s+(?:"[^"]*"|'[^']*'|[^'">])*)?>/g
    for (const file of vueFiles(SRC)) {
      const source = fs.readFileSync(file, 'utf8')
      const template = source.match(/<template>([\s\S]*)<\/template>/)?.[1] ?? ''
      const stripped = template.replace(/<!--[\s\S]*?-->/g, '')
      for (const match of stripped.matchAll(tagRe)) {
        const tag = match[0]
        if (!/\b(?:material-symbols-filled|icon-active)\b/.test(tag)) continue
        const staticClass = tag.match(/\sclass="([^"]*)"/)?.[1] ?? ''
        const dynamicClass = tag.match(/:class="([^"]*)"/)?.[1] ?? ''
        const hasStaticOutlined = /\bmaterial-symbols-outlined\b/.test(staticClass)
        const hasUnconditionalDynamicOutlined =
          /\bmaterial-symbols-outlined\b/.test(dynamicClass) &&
          !/[?:]\s*'[^']*\bmaterial-symbols-outlined\b/.test(dynamicClass)
        if (!hasStaticOutlined && !hasUnconditionalDynamicOutlined) {
          violations.push(`${path.relative(SRC, file)}: ${tag}`)
        }
      }
    }
    expect(violations).toEqual([])
  })

  it('declara font-display: block y comparte font-family con .material-symbols-filled', () => {
    const fontsCss = fs.readFileSync(path.join(SRC, 'styles/fonts.css'), 'utf8')
    expect(fontsCss).toMatch(
      /@font-face\s*\{[^}]*font-family:\s*'Material Symbols Outlined'[^}]*font-display:\s*block;/,
    )
    expect(fontsCss).toMatch(
      /\.material-symbols-outlined,\s*\.material-symbols-filled\s*\{[^}]*font-family:\s*'Material Symbols Outlined';/,
    )
  })
})

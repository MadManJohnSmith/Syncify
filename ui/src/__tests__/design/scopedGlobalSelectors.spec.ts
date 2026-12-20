/**
 * `:global(.x) .y` dentro de un `<style scoped>` compila a la regla `.x { ... }`
 * (el `.y` se pierde), y el estilo cae sobre el propio `<html>`. Así,
 * `:global(.render-lite) .fullscreen-backdrop__img { opacity: .14 }` dejaba toda
 * la app al 14 % en Linux sin pintado acelerado. El selector entero va dentro de
 * `:global(...)`.
 */
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { compileStyle, parse } from '@vue/compiler-sfc'

const FILE = resolve(__dirname, '../../components/player/FullscreenPlayer.vue')

function compiledSelectors(path: string): string[] {
  const source = readFileSync(path, 'utf8')
  const { descriptor } = parse(source, { filename: path })
  const selectors: string[] = []
  for (const style of descriptor.styles) {
    const out = compileStyle({ source: style.content, filename: path, id: 'data-v-test', scoped: !!style.scoped })
    for (const m of out.code.matchAll(/([^{}]+)\{/g)) selectors.push(m[1].trim())
  }
  return selectors
}

describe('scoped :global selectors', () => {
  it('keeps the render-lite backdrop rule on the backdrop image, not on <html>', () => {
    const selectors = compiledSelectors(FILE)
    expect(selectors).not.toContain('.render-lite')
    expect(selectors.some((s) => /^\.render-lite\s+\.fullscreen-backdrop__img$/.test(s))).toBe(true)
  })
})

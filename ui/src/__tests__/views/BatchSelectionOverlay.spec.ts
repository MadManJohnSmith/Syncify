/**
 * #884: la barra de selección de Lyrics y Metadata va encima de la lista, no
 * en el flujo, así que marcar la primera pista no empuja las filas.
 */
import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

describe.each(['LyricsView.vue', 'MetadataView.vue'])('%s batch selection bar', (file) => {
  const source = readFileSync(resolve(__dirname, '../../views', file), 'utf8')

  it('is an overlay on a positioned list, not part of the flow', () => {
    const bar = source.match(/<div v-if="selectedTracks.length > 0" data-testid="batch-selection-overlay" class="([^"]+)"/)
    expect(bar).not.toBeNull()
    expect(bar![1].split(' ').includes('absolute')).toBe(true)
    expect(bar![1].split(' ').includes('shrink-0')).toBe(false)
    expect(/class="[^"]*flex flex-col border-r border-line relative"/.test(source)).toBe(true)
  })
})

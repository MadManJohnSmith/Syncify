import { describe, expect, it } from 'vitest'
import {
  describeLyricsSelection,
  lyricsQualityRank,
  orderVersionsByQuality,
  pickBestLyricsVersion,
} from '../lyricsVersionChoice'

interface V { id: number; sync_level: string; pinned?: boolean; active?: boolean; obtained_at?: string | null }

const plain: V = { id: 1, sync_level: 'none' }
const line: V = { id: 2, sync_level: 'line' }
const word: V = { id: 3, sync_level: 'word' }
const syllable: V = { id: 4, sync_level: 'syllable' }

describe('lyricsQualityRank', () => {
  it('ordena sílaba > palabra > línea > texto plano y trata lo desconocido como plano', () => {
    expect(['syllable', 'word', 'line', 'none', 'otro', null, undefined].map(lyricsQualityRank))
      .toEqual([0, 1, 2, 3, 3, 3, 3])
  })
})

describe('pickBestLyricsVersion (#793)', () => {
  it('sin pin elige la de mejor calidad, sea cual sea el orden de entrada', () => {
    expect(pickBestLyricsVersion([plain, line, syllable, word])?.id).toBe(4)
    expect(pickBestLyricsVersion([plain, line, word])?.id).toBe(3)
    expect(pickBestLyricsVersion([plain, line])?.id).toBe(2)
    expect(pickBestLyricsVersion([plain])?.id).toBe(1)
  })

  it('con pin respeta la fijada aunque haya una de mejor calidad', () => {
    expect(pickBestLyricsVersion([{ ...plain, pinned: true }, syllable, word])?.id).toBe(1)
    expect(pickBestLyricsVersion([syllable, { ...line, pinned: true }])?.id).toBe(2)
  })

  it('a igual calidad gana la activa (el motor ya desempató por idioma y Fuente), luego la más reciente', () => {
    const a: V = { id: 10, sync_level: 'word', obtained_at: '2026-01-01 00:00:00' }
    const b: V = { id: 11, sync_level: 'word', obtained_at: '2026-02-01 00:00:00' }
    expect(pickBestLyricsVersion([a, b])?.id).toBe(11)
    expect(pickBestLyricsVersion([a, { ...b, active: false }, { ...a, id: 12, active: true }])?.id).toBe(12)
  })

  it('sin candidatas devuelve null', () => {
    expect(pickBestLyricsVersion([])).toBeNull()
  })
})

describe('orderVersionsByQuality', () => {
  it('ordena de mejor a peor sin mutar la entrada y sin mover el pin al principio', () => {
    const input: V[] = [plain, { ...line, pinned: true }, syllable, word]
    const ordered = orderVersionsByQuality(input)
    expect(ordered.map(v => v.id)).toEqual([4, 3, 2, 1])
    expect(input.map(v => v.id)).toEqual([1, 2, 4, 3])
  })
})

describe('describeLyricsSelection', () => {
  it('distingue la fijada de la elegida por calidad', () => {
    expect(describeLyricsSelection([plain, word])).toMatchObject({ reason: 'best', version: { id: 3 } })
    expect(describeLyricsSelection([{ ...plain, pinned: true }, word])).toMatchObject({ reason: 'pinned', version: { id: 1 } })
    expect(describeLyricsSelection([])).toBeNull()
  })
})

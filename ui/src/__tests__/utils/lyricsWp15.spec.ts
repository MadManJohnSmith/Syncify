import { describe, expect, it } from 'vitest'
import { parseLrc } from '@/utils/lrcParser'
import {
  buildLyricsDocument,
  buildLyricsItems,
  findActiveItemIndex,
  firstActiveItemIndex,
  itemState,
  nextStartSec,
  textDirection,
} from '@/utils/lyricsPresentation'

describe('WP-15 lyrics presentation', () => {
  it('PL-66: [offset:] moves lines and words; positive means sooner', () => {
    const [line] = parseLrc('[offset:+500]\n[00:05.00]<00:05.00>hi <00:05.40>there<00:06.00>')
    expect(line.timeSec).toBe(4.5)
    expect(line.words.map(w => w.startSec)).toEqual([4.5, 4.9])
    expect(line.words[1].endSec).toBe(5.5)
  })

  it('PL-67: lines that start together are active together', () => {
    const items = buildLyricsItems(parseLrc('[00:01.00]one\n[00:01.00]uno\n[00:03.00]two'))
    const active = findActiveItemIndex(items, 1.5)
    const first = firstActiveItemIndex(items, active)
    expect(items.map((_, i) => itemState(i, active, first))).toEqual(['active', 'active', 'upcoming'])
    expect(nextStartSec(items, 0)).toBe(3)
  })

  it('PL-65 and PL-61: direction follows the first letter; instrumentals have one name', () => {
    expect(textDirection('12 שלום')).toBe('rtl')
    expect(textDirection('hola')).toBe('ltr')
    expect(buildLyricsDocument({ content: '[Instrumental]', format: 'plain', sync_level: 'none' }).plainText)
      .toBe('Instrumental')
  })
})

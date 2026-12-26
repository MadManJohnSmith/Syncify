import { describe, expect, it } from 'vitest'
import { matchesQuery } from '@/utils/searchText'

describe('client-side search filters (X-55)', () => {
  it('ignores diacritics, case and surrounding spaces', () => {
    expect(matchesQuery('  beyonce ', 'Beyoncé')).toBe(true)
    expect(matchesQuery('BJÖRK', null, 'bjork')).toBe(true)
    expect(matchesQuery('   ', 'anything')).toBe(true)
    expect(matchesQuery('abba', 'Beyoncé', undefined)).toBe(false)
  })
})

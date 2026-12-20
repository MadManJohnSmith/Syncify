import { describe, expect, it } from 'vitest'
import { hasServiceLogo, normalizeServiceKey, resolveServiceLogo } from '@/utils/serviceLogos'

describe('serviceLogos', () => {
  it('resolves exact ids and their variants to the same mark', () => {
    expect(resolveServiceLogo('spotify')?.key).toBe('spotify')
    expect(resolveServiceLogo('spotify_color')?.key).toBe('spotify')
    expect(resolveServiceLogo('lrclib_synced')?.key).toBe('lrclib')
    expect(resolveServiceLogo('Apple Music')?.key).toBe('apple_music')
    expect(resolveServiceLogo('Last.fm')?.key).toBe('lastfm')
  })

  it('does not match a service that merely shares a prefix', () => {
    expect(resolveServiceLogo('spotifyx')).toBeNull()
    expect(hasServiceLogo('local')).toBe(false)
  })

  it('returns null for empty ids', () => {
    expect(resolveServiceLogo(null)).toBeNull()
    expect(resolveServiceLogo('  ')).toBeNull()
    expect(normalizeServiceKey(undefined)).toBe('')
  })

  it('flags black marks that need inversion on dark themes', () => {
    expect(resolveServiceLogo('tidal')?.monoDark).toBe(true)
    expect(resolveServiceLogo('qobuz')?.monoDark).toBeUndefined()
  })
})

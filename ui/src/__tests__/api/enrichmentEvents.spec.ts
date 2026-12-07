import { describe, expect, it } from 'vitest'
import { parseEnrichmentEvent } from '@/api/enrichmentEvents'

describe('parseEnrichmentEvent', () => {
  it('normaliza contadores inválidos y currentTrack ausente', () => {
    expect(
      parseEnrichmentEvent({
        kind: 'musicbrainz',
        status: 'started',
        total: Number.NaN,
        current: -1,
        enriched: '3',
        failed: Infinity,
      })
    ).toMatchObject({
      total: 0,
      current: 0,
      enriched: 0,
      failed: 0,
      currentTrack: null,
    })
  })

  it('ignora un kind desconocido', () => {
    expect(parseEnrichmentEvent({ kind: 'lastfm_genre', status: 'started' })).toBeNull()
    expect(parseEnrichmentEvent({ type: 'lastfm_genre', status: 'started' })).toBeNull()
  })
})

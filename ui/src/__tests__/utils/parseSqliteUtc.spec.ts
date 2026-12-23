import { describe, it, expect } from 'vitest'
import { parseSqliteUtc } from '@/utils/statusTelemetry'

// C-29/S-27: SQLite guarda UTC sin zona. Leerlo con new Date() lo tomaba como
// hora local y en México «Last synced» decía «Just now» durante 6 horas.
describe('parseSqliteUtc', () => {
  it('reads a zone-less SQLite timestamp as UTC', () => {
    expect(parseSqliteUtc('2026-12-22 20:00:00')?.toISOString()).toBe('2026-12-22T20:00:00.000Z')
  })

  it('keeps an explicit offset', () => {
    expect(parseSqliteUtc('2026-12-22T14:00:00-06:00')?.toISOString()).toBe('2026-12-22T20:00:00.000Z')
    expect(parseSqliteUtc('2026-12-22T20:00:00Z')?.toISOString()).toBe('2026-12-22T20:00:00.000Z')
  })

  it('returns null for empty or unreadable values', () => {
    expect(parseSqliteUtc('')).toBeNull()
    expect(parseSqliteUtc('not a date')).toBeNull()
  })
})

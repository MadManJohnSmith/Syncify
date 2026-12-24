/**
 * downloadProgress.spec.ts — tiempo restante y guía por motivo.
 */
import { describe, it, expect } from 'vitest'
import { formatEta, trackEtaSeconds, toDownloadRow, type EnrichedQueueItem } from '@/utils/downloadRow'
import { CAUSE_GUIDE, describeFailure, FAILURE_CAUSES } from '@/utils/downloadFailure'
import { getQualityStyle, getServiceIcon, getServiceStyle } from '@/utils/serviceBadges'

const item = (extra: Partial<EnrichedQueueItem> = {}): EnrichedQueueItem => ({
  id: 1,
  track_id: 1,
  title: 'T',
  artist: 'A',
  status: 'downloading',
  priority: 50,
  progress_percent: 0,
  error_message: null,
  created_at: '2026-01-01T00:00:00Z',
  started_at: null,
  completed_at: null,
  ...extra,
})

const context = { accountLabel: () => 'Auto', throughputKbps: 0, paused: false }

describe('formatEta', () => {
  it.each([
    [0.2, '1s'],
    [42, '42s'],
    [65, '1m 05s'],
    [600, '10m'],
    [3725, '1h 02m'],
  ])('%s s → %s', (seconds, text) => expect(formatEta(seconds)).toBe(text))

  it('sin dato válido no inventa un tiempo', () => {
    expect(formatEta(null)).toBeNull()
    expect(formatEta(NaN)).toBeNull()
    expect(formatEta(-3)).toBeNull()
  })
})

describe('trackEtaSeconds', () => {
  it('es lo que falta entre la velocidad', () => {
    // 10 MiB restantes a 1024 KB/s = 10 s.
    expect(trackEtaSeconds(item({ total_bytes: 20 * 1048576, bytes_downloaded: 10 * 1048576 }), 1024)).toBe(10)
  })

  it('sin tamaño total, sin velocidad o ya terminada no hay tiempo', () => {
    expect(trackEtaSeconds(item({ bytes_downloaded: 5 }), 1024)).toBeNull()
    expect(trackEtaSeconds(item({ total_bytes: 100, bytes_downloaded: 10 }), 0)).toBeNull()
    expect(trackEtaSeconds(item({ total_bytes: 100, bytes_downloaded: 100 }), 1024)).toBeNull()
  })

  it('la fila activa lo muestra junto a la velocidad', () => {
    const row = toDownloadRow(
      item({ total_bytes: 20 * 1048576, bytes_downloaded: 10 * 1048576, instant_kbps: 1024 }),
      'downloading',
      context,
    )
    expect(row.note).toContain('10.0 MB / 20.0 MB')
    expect(row.note).toContain('1.0 MB/s')
    expect(row.note).toContain('10s left')
  })

  it('sin tamaño total la fila no muestra tiempo', () => {
    const row = toDownloadRow(item({ bytes_downloaded: 4 * 1048576, instant_kbps: 512 }), 'downloading', context)
    expect(row.note).not.toContain('left')
  })
})

describe('CAUSE_GUIDE', () => {
  it('toda causa tiene qué pasó, qué hacer y una acción', () => {
    for (const { cause } of FAILURE_CAUSES) {
      const guide = CAUSE_GUIDE[cause]
      expect(guide.what.length, cause).toBeGreaterThan(10)
      expect(guide.todo.length, cause).toBeGreaterThan(5)
      expect(guide.actions.length, cause).toBeGreaterThan(0)
    }
  })

  it('identidad lleva primero a revisar y sin certeza el reintento no es lo principal', () => {
    expect(CAUSE_GUIDE.identity.actions[0]).toBe('review')
  })
})

describe('serviceBadges (compartidas con Biblioteca)', () => {
  it('estilo e inicial salen del mismo nombre canónico', () => {
    expect(getServiceIcon('apple')).toBe('AM')
    expect(getServiceIcon('qobuz')).toBe('Q')
    expect(getServiceStyle('Qobuz')).toContain('#1a8fe3')
    expect(getServiceStyle('desconocido')).toBe('bg-gray-500 text-white')
  })

  it('la calidad entregada de Descargas recibe el mismo color que la de Biblioteca', () => {
    expect(getQualityStyle('FLAC 24-bit / 96.0kHz')).toContain('quality-gold')
    expect(getQualityStyle('FLAC 16-bit / 44.1kHz')).toContain('quality-silver')
    expect(getQualityStyle('AAC 320 kbps')).toContain('warn')
  })
})

describe('clases de fallo del backend', () => {
  // Las que persiste worker.rs. Una sin texto propio cae en «Unexpected error».
  it.each([
    'auth_invalid', 'auth_refreshable', 'entitlement_denied', 'rejected_quality', 'region_restricted',
    'unavailable_from_provider', 'rate_limited', 'temporary_network_failure', 'network_exhausted', 'timeout',
    'malformed_provider_payload', 'qobuz_preview_payload', 'identity_conflict', 'metadata_resolution_failed',
    'audio_validation_failed', 'delivery_verification_failed', 'file_verification_failed', 'tagging_failed',
    'filesystem_failed', 'database_failed', 'internal_error', 'no_downloadable_source', 'account_unavailable',
  ])('%s tiene su texto', (failureClass) => {
    expect(describeFailure(failureClass, { service: 'Tidal', requested: 'Lossless' }).title).not.toMatch(/^Unexpected error/)
  })
})

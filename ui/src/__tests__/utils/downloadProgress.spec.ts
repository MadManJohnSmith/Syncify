/**
 * downloadProgress.spec.ts — tiempo restante y guía por motivo.
 */
import { describe, it, expect } from 'vitest'
import { attemptsLabel, formatEta, trackEtaSeconds, toDownloadRow, type EnrichedQueueItem } from '@/utils/downloadRow'
import { CAUSE_GUIDE, describeFailure, FAILURE_CAUSES } from '@/utils/downloadFailure'
import { getQualityStyle } from '@/utils/serviceBadges'
import { getServiceInitial, getServiceSolidBadgeClass } from '@/utils/serviceMetadata'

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
    expect(getServiceInitial('apple')).toBe('AM')
    expect(getServiceInitial('qobuz')).toBe('Q')
    expect(getServiceSolidBadgeClass('Qobuz')).toContain('bg-provider-qobuz')
    expect(getServiceSolidBadgeClass('desconocido')).toBe('bg-gray-500 text-white')
  })

  it('la calidad entregada de Descargas recibe el mismo color que la de Biblioteca', () => {
    expect(getQualityStyle('FLAC 24-bit / 96.0kHz')).toContain('quality-gold')
    expect(getQualityStyle('FLAC 16-bit / 44.1kHz')).toContain('quality-silver')
    expect(getQualityStyle('AAC 320 kbps')).toContain('warn')
  })
})

describe('clases de fallo del backend', () => {
  // Todas las clases que persiste worker.rs (`failure_class_for` y `permanent_failure_class_for`).
  // Una sin texto propio cae en «Unexpected error».
  const ALL_BACKEND_CLASSES = [
    'auth_invalid', 'auth_refreshable', 'entitlement_denied', 'rejected_quality', 'region_restricted',
    'unavailable_from_provider', 'rate_limited', 'temporary_network_failure', 'network_exhausted', 'timeout',
    'malformed_provider_payload', 'qobuz_preview_payload', 'identity_conflict', 'needs_review',
    'metadata_resolution_failed', 'audio_validation_failed', 'delivery_verification_failed',
    'file_verification_failed', 'tagging_failed', 'filesystem_failed', 'database_failed',
    'repair_input_changed', 'cancelled', 'internal_error', 'no_downloadable_source',
    'account_unavailable', 'no_provider',
  ]

  it.each(ALL_BACKEND_CLASSES)('%s tiene su texto en lenguaje claro sin remitir al detalle técnico', (failureClass) => {
    const info = describeFailure(failureClass, { service: 'Tidal', requested: 'Lossless' })
    expect(info.title).not.toMatch(/^Unexpected error/)
    expect(info.what.toLowerCase()).not.toContain('technical detail')
    expect(info.todo.toLowerCase()).not.toContain('technical detail')
  })

  it('ninguna guía de grupo remite al detalle técnico', () => {
    for (const guide of Object.values(CAUSE_GUIDE)) {
      expect(guide.what.toLowerCase()).not.toContain('technical detail')
      expect(guide.todo.toLowerCase()).not.toContain('technical detail')
    }
  })

  it('muestra el detalle estructurado del backend inline y cae con gracia en filas legacy sin detalle', () => {
    const verificationWithDetail = describeFailure('delivery_verification_failed', {
      service: 'Qobuz',
      requested: 'Lossless',
      detail: {
        kind: 'delivery_verification',
        summary: 'The downloaded file failed multiple verification checks.',
        reasons: [
          "The track's recording code (ISRC) does not match your library entry.",
          'Track duration mismatch (downloaded 180.0s vs expected 215.5s).',
        ],
      },
    })
    expect(verificationWithDetail.what).toBe('The downloaded file failed multiple verification checks.')
    expect(verificationWithDetail.reasons).toHaveLength(2)

    const verificationLegacy = describeFailure('delivery_verification_failed', {
      service: 'Qobuz',
      requested: 'Lossless',
      detail: null,
    })
    expect(verificationLegacy.what).toContain('did not match the expected track')
    expect(verificationLegacy.reasons).toBeUndefined()

    const dbWithDetail = describeFailure('database_failed', {
      service: 'Qobuz',
      requested: 'Lossless',
      detail: {
        kind: 'database_write',
        summary: 'Syncify could not save this download to the library database because the disk is full.',
      },
    })
    expect(dbWithDetail.what).toContain('disk is full')

    const repairChanged = describeFailure('repair_input_changed', {
      service: 'Tidal',
      requested: 'Lossless',
    })
    expect(repairChanged.title).toBe('Track file changed before completion')
    expect(repairChanged.actions).toEqual(['retry'])
  })

  it('formats failure titles, descriptions, primary actions, and terminal attempt labels', () => {
    expect(describeFailure('identity_conflict', { service: 'Tidal', requested: 'Lossless' })).toMatchObject({
      cause: 'identity',
      title: 'No certain edition match',
      actions: ['search', 'review', 'retry'],
    })
    expect(describeFailure('network_exhausted', { service: 'Qobuz', requested: 'Hi-Res' })).toMatchObject({
      cause: 'network',
      title: 'Connection dropped',
      what: 'Every automatic retry failed.',
      actions: ['retry'],
    })
    expect(describeFailure('unavailable_from_provider', { service: 'Tidal', requested: 'Lossless' })).toMatchObject({
      cause: 'no_source',
      title: 'Removed from Tidal',
      actions: ['search', 'retry'],
    })
    expect(describeFailure('auth_invalid', { service: 'Tidal', requested: 'Hi-Res' })).toMatchObject({
      cause: 'auth',
      title: 'Tidal sign-in expired',
      actions: ['accounts', 'retry'],
    })
    expect(describeFailure('rejected_quality', { service: 'Qobuz', requested: 'Lossless' })).toMatchObject({
      cause: 'quality',
      title: 'Not available in Lossless',
      actions: ['settings', 'retry'],
    })
    const terminalLabel = attemptsLabel(item({ status: 'failed', retry_count: 99 }))
    expect(terminalLabel).toContain('Stopped after a terminal failure')
    expect(terminalLabel).not.toContain('99')
  })
})

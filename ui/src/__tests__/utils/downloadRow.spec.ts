/**
 * D-03: un fallo con reintento automático programado se muestra en la cola
 * con su hora, no como Failed.
 */
import { describe, it, expect } from 'vitest'
import { rowStatus, scheduledRetryAt } from '@/utils/downloadRow'
import type { EnrichedQueueItem } from '@/utils/downloadRow'

const base = { id: 1, track_id: 1, status: 'failed' } as unknown as EnrichedQueueItem

describe('reintento automático programado (D-03)', () => {
    const now = Date.parse('2026-12-24T10:00:00Z')

    it('con next_attempt_at futuro es un reintento programado y la fila va a la cola', () => {
        const item = { ...base, next_attempt_at: '2099-12-24 10:30:00' } as EnrichedQueueItem
        expect(scheduledRetryAt(item, now)?.toISOString()).toBe('2099-12-24T10:30:00.000Z')
        expect(rowStatus(item)).toBe('queued')
    })

    it('con next_attempt_at pasado o sin él, sigue siendo Failed', () => {
        expect(scheduledRetryAt({ ...base, next_attempt_at: '2026-12-24 09:00:00' }, now)).toBeNull()
        expect(rowStatus({ ...base, next_attempt_at: null } as EnrichedQueueItem)).toBe('failed')
    })

    it('una fila que no está fallida no tiene reintento programado', () => {
        expect(scheduledRetryAt({ status: 'queued', next_attempt_at: '2099-01-01 00:00:00' }, now)).toBeNull()
    })
})

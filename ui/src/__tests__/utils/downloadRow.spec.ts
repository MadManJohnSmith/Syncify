/**
 * D-03: un fallo con reintento automático programado se muestra en la cola
 * con su hora, no como Failed.
 */
import { describe, it, expect } from 'vitest'
import { formatBytes, formatSizeMb, formatSpeed, rowStatus, scheduledRetryAt, toDownloadRow } from '@/utils/downloadRow'
import { heldAccountNotice, serviceConnectionLabel, serviceConnectionState } from '@/utils/serviceConnection'
import { formatSpeed as formatPhaseSpeed } from '@/utils/downloadPhase'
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

describe('formatBytes', () => {
    it('preserves default formatting (empty="0 B", minUnit="KB", maxUnit="GB")', () => {
        expect(formatBytes(null)).toBe('0 B')
        expect(formatBytes(undefined)).toBe('0 B')
        expect(formatBytes(0)).toBe('0 B')
        expect(formatBytes(-100)).toBe('0 B')
        expect(formatBytes(Number.NaN)).toBe('0 B')
        expect(formatBytes(512)).toBe('0.5 KB')
        expect(formatBytes(2048)).toBe('2.0 KB')
        expect(formatBytes(5 * 1024 * 1024)).toBe('5.0 MB')
        expect(formatBytes(2 * 1024 ** 3)).toBe('2.00 GB')
    })

    it('supports DashboardView ("0 Bytes"/"Bytes") and StatusBar ("0 B"/"B") storage formatting', () => {
        const dashOpts = {
            empty: '0 Bytes',
            byteLabel: 'Bytes' as const,
            minUnit: 'B' as const,
            maxUnit: 'YB' as const,
            decimals: 2,
            trimTrailingZeros: true,
        }
        expect(formatBytes(0, dashOpts)).toBe('0 Bytes')
        expect(formatBytes(512, dashOpts)).toBe('512 Bytes')
        expect(formatBytes(1024, dashOpts)).toBe('1 KB')
        expect(formatBytes(1536, dashOpts)).toBe('1.5 KB')
        expect(formatBytes(1024 ** 4, dashOpts)).toBe('1 TB')

        const barOpts = { ...dashOpts, empty: '0 B', byteLabel: 'B' as const }
        expect(formatBytes(0, barOpts)).toBe('0 B')
        expect(formatBytes(512, barOpts)).toBe('512 B')
        expect(formatBytes(1536, barOpts)).toBe('1.5 KB')
    })

    it('supports MetadataView, FullscreenPlayer, and OnboardingWizard option variants', () => {
        expect(formatBytes(null, { empty: '—', minUnit: 'B' })).toBe('—')
        expect(formatBytes(512, { empty: '—', minUnit: 'B' })).toBe('512 B')
        expect(formatBytes(2048, { empty: '—', minUnit: 'B' })).toBe('2.0 KB')

        const playerOpts = { empty: '—', minUnit: 'KB' as const, maxUnit: 'MB' as const, decimals: { KB: 0, MB: 1 } }
        expect(formatBytes(null, playerOpts)).toBe('—')
        expect(formatBytes(500 * 1024, playerOpts)).toBe('500 KB')
        expect(formatBytes(2 * 1024 ** 3, playerOpts)).toBe('2048.0 MB')

        const diskOpts = {
            empty: '',
            units: ['B', 'MB', 'GB'] as const,
            decimals: { B: 0, MB: 0, GB: 1 },
            trimTrailingZeros: true,
            compactAbove: 100,
        }
        expect(formatBytes(0, diskOpts)).toBe('')
        expect(formatBytes(512_000, diskOpts)).toBe('512000 B')
        expect(formatBytes(256 * 1024 ** 2, diskOpts)).toBe('256 MB')
        expect(formatBytes(12.5 * 1024 ** 3, diskOpts)).toBe('12.5 GB')
        expect(formatBytes(10 * 1024 ** 3, diskOpts)).toBe('10 GB')
        expect(formatBytes(128.4 * 1024 ** 3, diskOpts)).toBe('128 GB')
    })
})

describe('formatSizeMb', () => {
    it('formats MB and GB with configurable precision and empty fallback', () => {
        expect(formatSizeMb(null)).toBe('0 MB')
        expect(formatSizeMb(0)).toBe('0 MB')
        expect(formatSizeMb(-10)).toBe('0 MB')
        expect(formatSizeMb(Number.NaN)).toBe('0 MB')
        expect(formatSizeMb(512.4)).toBe('512 MB')
        expect(formatSizeMb(1536)).toBe('1.5 GB')
        expect(formatSizeMb(1536, { gbDecimals: 2 })).toBe('1.50 GB')
        expect(formatSizeMb(0, { empty: '—' })).toBe('—')
    })
})

describe('formatSpeed delegation', () => {
    it('preserves downloadRow KB/s + "0 KB/s" and downloadPhase KiB/s + "" defaults', () => {
        expect(formatSpeed(0)).toBe('0 KB/s')
        expect(formatSpeed(null)).toBe('0 KB/s')
        expect(formatSpeed(512)).toBe('512 KB/s')
        expect(formatSpeed(1536)).toBe('1.5 MB/s')

        expect(formatPhaseSpeed(0)).toBe('')
        expect(formatPhaseSpeed(null)).toBe('')
        expect(formatPhaseSpeed(512)).toBe('512 KiB/s')
        expect(formatPhaseSpeed(1536)).toBe('1.5 MiB/s')
    })
})

const blockedRow = {
    id: 1,
    track_id: 1,
    status: 'queued',
    service_name: 'qobuz',
    blocked_reason: 'account_blocked',
} as unknown as Parameters<typeof toDownloadRow>[0]

describe('a provider-blocked account', () => {
    it('is not presented as something reconnecting fixes', () => {
        for (const status of [
            { credentials_invalid: true, invalid_reason: 'account_blocked' },
            { credentials_invalid: true, invalidReason: 'account_blocked' },
        ]) {
            expect(serviceConnectionState(status)).toBe('blocked')
            expect(serviceConnectionLabel(status)).not.toBe(serviceConnectionLabel({ credentials_invalid: true }))
        }
    })

    it('a check that could not be made is not shown as a reconnect request', () => {
        const status = { credentials_invalid: true, invalid_reason: 'check_pending' }
        expect(serviceConnectionState(status)).toBe('checking')
    })

    it('offers no reconnect notice for states reconnecting does not solve', () => {
        for (const invalid_reason of ['account_blocked', 'check_pending']) {
            const notice = heldAccountNotice({ invalid_reason }, 'Qobuz')
            expect(notice).not.toBeNull()
            expect(`${notice?.badge} ${notice?.title}`).not.toMatch(/reconnect|reauth/i)
        }
        expect(heldAccountNotice({ invalid_reason: 'token_expired' }, 'Qobuz')).toBeNull()
    })

    it('stops the queued row and points to the provider, with no reconnect cause', () => {
        const row = toDownloadRow(blockedRow, 'queued', { paused: false, accountLabel: () => null } as unknown as Parameters<typeof toDownloadRow>[2])

        expect(row.blocked).toBe('account_blocked')
        expect(row.note).toMatch(/blocked your account/)
        expect(row.note).not.toMatch(/reconnect|sign-in/i)
    })
})

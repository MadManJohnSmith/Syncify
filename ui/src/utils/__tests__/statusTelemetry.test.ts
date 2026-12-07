/**
 * Regression tests for FE-7: the status bar must derive every value from
 * real application state (sync tasks, service statuses, download progress
 * events) instead of hardcoded telemetry like 'Wi-Fi', '12.3 MB/s',
 * 'Calculating...', 'Just now' or the invented 'Connection timeout'.
 */

import { describe, it, expect } from 'vitest'
import {
  deriveSyncState,
  deriveSyncErrorMessage,
  estimateRemainingMs,
  formatDownloadSpeed,
  formatRelativeTime,
  formatRemainingDuration,
  isTerminalDownloadStatus,
  parseSqliteUtc,
  type SyncTaskLike,
} from '../statusTelemetry'

const NOW = Date.UTC(2026, 9, 1, 12, 0, 0) // 2026-10-01T12:00:00Z

function task(overrides: Partial<SyncTaskLike>): SyncTaskLike {
  return { type: 'sync', status: 'running', ...overrides }
}

describe('deriveSyncState', () => {

  it('reports error for requires_auth sync failures', () => {
    expect(deriveSyncState([task({ status: 'requires_auth' })])).toBe('error')
  })

  it('keeps syncing while other tasks run even if a sync already failed', () => {
    expect(deriveSyncState([task({ status: 'failed' }), task({ status: 'running' })])).toBe('syncing')
  })
})

describe('deriveSyncErrorMessage', () => {

  it('returns the real error message of the latest failed sync', () => {
    const tasks: SyncTaskLike[] = [
      task({ status: 'failed', error: 'Old failure', startedAt: 1 }),
      task({ status: 'failed', error: 'Qobuz session expired', startedAt: 2 }),
    ]
    expect(deriveSyncErrorMessage(tasks)).toBe('Qobuz session expired')
  })

  it('falls back to a generic message when the task carries no error text', () => {
    expect(deriveSyncErrorMessage([task({ status: 'failed' })])).toBe('Sync failed')
  })
})

describe('formatDownloadSpeed', () => {

  it('never returns the old hardcoded fake value', () => {
    for (const v of [null, -5, 1, 999, 5000]) {
      expect(formatDownloadSpeed(v)).not.toBe('12.3 MB/s')
    }
  })
})

describe('parseSqliteUtc + formatRelativeTime', () => {
  it('parses SQLite CURRENT_TIMESTAMP values as UTC', () => {
    const parsed = parseSqliteUtc('2026-10-01 11:55:00')
    expect(parsed).not.toBeNull()
    expect(parsed!.getTime()).toBe(Date.UTC(2026, 9, 1, 11, 55, 0))
  })

  it('formats relative times from the real last_synced value', () => {
    expect(formatRelativeTime(new Date(NOW - 30_000), NOW)).toBe('Just now')
    expect(formatRelativeTime(new Date(NOW - 5 * 60_000), NOW)).toBe('5 min ago')
    expect(formatRelativeTime(new Date(NOW - 2 * 3_600_000), NOW)).toBe('2 hours ago')
    expect(formatRelativeTime(new Date(NOW - 26 * 3_600_000), NOW)).toBe('Yesterday')
  })
})

describe('estimateRemainingMs (sync ETA)', () => {
  it('extrapolates from elapsed time and progress', () => {
    const startedAt = NOW - 100_000
    // 50% done after 100s → ~100s remaining
    expect(estimateRemainingMs(startedAt, 50, NOW)).toBeCloseTo(100_000, 0)
  })

  it('returns null when progress gives no basis for an estimate', () => {
    const startedAt = NOW - 100_000
    expect(estimateRemainingMs(startedAt, 0, NOW)).toBeNull()
    expect(estimateRemainingMs(startedAt, 100, NOW)).toBeNull()
    expect(estimateRemainingMs(NOW, 50, NOW)).toBeNull()
  })
})



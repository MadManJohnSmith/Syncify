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
  const cases: Array<{ name: string; actual: () => unknown; expected: unknown }> = [
    {
      name: 'reports error for requires_auth sync failures',
      actual: () => deriveSyncState([task({ status: 'requires_auth' })]),
      expected: 'error',
    },
    {
      name: 'keeps syncing while other tasks run even if a sync already failed',
      actual: () => deriveSyncState([task({ status: 'failed' }), task({ status: 'running' })]),
      expected: 'syncing',
    },
    {
      name: 'returns the real error message of the latest failed sync',
      actual: () =>
        deriveSyncErrorMessage([
          task({ status: 'failed', error: 'Old failure', startedAt: 1 }),
          task({ status: 'failed', error: 'Qobuz session expired', startedAt: 2 }),
        ]),
      expected: 'Qobuz session expired',
    },
  ]

  it.each(cases)('$name', ({ actual, expected }) => {
    expect(actual()).toBe(expected)
  })
})


describe('parseSqliteUtc + formatRelativeTime', () => {
  it('parses SQLite CURRENT_TIMESTAMP values as UTC', () => {
    const parsed = parseSqliteUtc('2026-10-01 11:55:00')
    expect(parsed).not.toBeNull()
    expect(parsed!.getTime()).toBe(Date.UTC(2026, 9, 1, 11, 55, 0))
  })

  const cases: Array<{ name: string; actual: () => unknown; expected: unknown }> = [
    { name: 'Just now', actual: () => formatRelativeTime(new Date(NOW - 30_000), NOW), expected: 'Just now' },
    { name: '5 min ago', actual: () => formatRelativeTime(new Date(NOW - 5 * 60_000), NOW), expected: '5 min ago' },
    { name: '2 hours ago', actual: () => formatRelativeTime(new Date(NOW - 2 * 3_600_000), NOW), expected: '2 hours ago' },
    { name: 'Yesterday', actual: () => formatRelativeTime(new Date(NOW - 26 * 3_600_000), NOW), expected: 'Yesterday' },
    {
      name: 'no estimate without progress',
      actual: () => estimateRemainingMs(NOW - 100_000, 0, NOW),
      expected: null,
    },
    {
      name: 'no estimate when progress is complete',
      actual: () => estimateRemainingMs(NOW - 100_000, 100, NOW),
      expected: null,
    },
    {
      name: 'no estimate without elapsed time',
      actual: () => estimateRemainingMs(NOW, 50, NOW),
      expected: null,
    },
  ]

  it.each(cases)('formats telemetry: $name', ({ actual, expected }) => {
    expect(actual()).toBe(expected)
  })
})

describe('estimateRemainingMs (sync ETA)', () => {
  it('extrapolates from elapsed time and progress', () => {
    const startedAt = NOW - 100_000
    // 50% done after 100s → ~100s remaining
    expect(estimateRemainingMs(startedAt, 50, NOW)).toBeCloseTo(100_000, 0)
  })
})

describe('formatRelativeTime styles', () => {
  it('supports compact style (DashboardView parity)', () => {
    expect(formatRelativeTime(new Date(NOW - 30_000), NOW, { style: 'compact' })).toBe('Just now')
    expect(formatRelativeTime(new Date(NOW - 5 * 60_000), NOW, { style: 'compact' })).toBe('5m ago')
    expect(formatRelativeTime(new Date(NOW - 2 * 3_600_000), NOW, { style: 'compact' })).toBe('2h ago')
    expect(formatRelativeTime(new Date(NOW - 3 * 86_400_000), NOW, { style: 'compact' })).toBe('3d ago')
    expect(formatRelativeTime(null, NOW, { style: 'compact' })).toBe('Just now')
    expect(formatRelativeTime(new Date(Number.NaN), NOW, { style: 'compact' })).toBe('Just now')
  })

  it('supports hours style (useAccountsStatus parity)', () => {
    expect(formatRelativeTime(new Date(NOW - 45 * 60_000), NOW, { style: 'hours' })).toBe('Just now')
    expect(formatRelativeTime(new Date(NOW - 2 * 3_600_000), NOW, { style: 'hours' })).toBe('2h ago')
    expect(formatRelativeTime(new Date(NOW - 26 * 3_600_000), NOW, { style: 'hours' })).toBe('1 day ago')
    expect(formatRelativeTime(new Date(NOW - 3 * 86_400_000), NOW, { style: 'hours' })).toBe('3 days ago')
    expect(formatRelativeTime(null, NOW, { style: 'hours' })).toBe('Just now')
  })

  it('handles future timestamps and null/invalid dates safely', () => {
    expect(formatRelativeTime(new Date(NOW + 60_000), NOW)).toBe('Just now')
    expect(formatRelativeTime(null, NOW)).toBe('Just now')
    expect(formatRelativeTime(new Date(Number.NaN), NOW)).toBe('Just now')
  })
})

describe('formatDownloadSpeed', () => {
  it('preserves default KB/s and MB/s formatting with em dash fallback', () => {
    expect(formatDownloadSpeed(null)).toBe('—')
    expect(formatDownloadSpeed(undefined)).toBe('—')
    expect(formatDownloadSpeed(0)).toBe('—')
    expect(formatDownloadSpeed(-50)).toBe('—')
    expect(formatDownloadSpeed(Number.NaN)).toBe('—')
    expect(formatDownloadSpeed(512.4)).toBe('512 KB/s')
    expect(formatDownloadSpeed(1536)).toBe('1.5 MB/s')
  })

  it('supports custom empty fallback and binaryUnits (KiB/s, MiB/s)', () => {
    expect(formatDownloadSpeed(0, { empty: '0 KB/s' })).toBe('0 KB/s')
    expect(formatDownloadSpeed(null, { empty: '', binaryUnits: true })).toBe('')
    expect(formatDownloadSpeed(512.4, { binaryUnits: true })).toBe('512 KiB/s')
    expect(formatDownloadSpeed(1536, { binaryUnits: true })).toBe('1.5 MiB/s')
  })
})




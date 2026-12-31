/**
 * Unit tests for useToast composable (TASK-28)
 * Tests auto-dismiss, pauseToast, and resumeToast timing logic.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { useToast, MAX_VISIBLE_TOASTS } from '@/composables/useToast'
import {
  formatActionError,
  isSourceIdentityMissing,
  reportActionError,
  reportSourceAwareError,
} from '@/composables/useActionError'

describe('useToast pauseToast & resumeToast', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach(t => dismiss(t.id))
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('keeps history unread when auto-evicted past MAX_VISIBLE_TOASTS and marks read on explicit dismiss', () => {
    const { info, toasts, history, dismiss } = useToast()
    const firstId = info('Synced')
    for (let i = 0; i < MAX_VISIBLE_TOASTS; i++) {
      info(`Info ${i + 1}`)
    }

    expect(toasts.value.length).toBe(MAX_VISIBLE_TOASTS)
    expect(toasts.value.some(t => t.id === firstId)).toBe(false)
    expect(history.value.find(h => h.id === firstId)?.read).toBe(false)

    const visibleId = toasts.value[0].id
    dismiss(visibleId)
    expect(history.value.find(h => h.id === visibleId)?.read).toBe(true)
  })

  it('X-26: normal toasts never evict a persistent error', () => {
    const { error, info, toasts } = useToast()
    const errorId = error('Download failed', 'Timeout')
    for (let i = 0; i < MAX_VISIBLE_TOASTS + 2; i++) info(`Info ${i + 1}`)
    expect(toasts.value.length).toBe(MAX_VISIBLE_TOASTS)
    expect(toasts.value.some(t => t.id === errorId)).toBe(true)
  })

  it('X-25: a batch that had an error stays an error and stays open', () => {
    const { toasts, notify } = useToast()
    notify({ type: 'error', title: 'Track failed', batchKey: 'dl', category: 'download', critical: true })
    notify({ type: 'success', title: 'Track done', batchKey: 'dl', category: 'download', critical: true })
    expect(toasts.value[0].type).toBe('error')
    expect(toasts.value[0].title).toBe('Track failed')
    expect(toasts.value[0].autoDismiss).toBe(false)
  })

  it('pauses auto-dismiss timer and freezes remaining time', () => {
    const { info, toasts, pauseToast, resumeToast } = useToast()
    const id = info('Test Title', 'Testing pause')
    expect(toasts.value.length).toBe(1)
    const toast = toasts.value[0]
    expect(toast.paused).toBe(false)
    expect(toast.duration).toBe(4000)

    // Advance 1500ms
    vi.advanceTimersByTime(1500)
    expect(toasts.value.length).toBe(1)

    // Pause the toast
    pauseToast(id)
    expect(toast.paused).toBe(true)
    expect(toast.timerRemaining).toBeLessThanOrEqual(2500)
    expect(toast.timerRemaining).toBeGreaterThanOrEqual(2400)

    // Advance 5000ms while paused - toast should NOT be dismissed
    vi.advanceTimersByTime(5000)
    expect(toasts.value.length).toBe(1)
    expect(toast.paused).toBe(true)

    // Resume the toast
    resumeToast(id)
    expect(toast.paused).toBe(false)

    // Advance 2000ms - still visible because remaining was ~2500ms
    vi.advanceTimersByTime(2000)
    expect(toasts.value.length).toBe(1)

    // Advance remaining 600ms - toast should dismiss
    vi.advanceTimersByTime(600)
    expect(toasts.value.length).toBe(0)
  })
})

describe('useActionError helper', () => {
  beforeEach(() => {
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach(t => dismiss(t.id))
  })

  it('normalizes unknown error values and strips stack trace noise', () => {
    expect(formatActionError(new Error('Database locked'))).toBe('Database locked')
    expect(formatActionError('  IPC rejected\n    at invoke (tauri.ts:10:2)  ')).toBe('IPC rejected')
    expect(formatActionError('Migration failed\nstack backtrace:\n  0: rust_begin_unwind')).toBe('Migration failed')
    expect(formatActionError({ message: 'Permission denied' })).toBe('Permission denied')
    expect(formatActionError({ error: 'Disk full' })).toBe('Disk full')
    expect(formatActionError(new Error('   '), 'Fallback reason')).toBe('Fallback reason')
    expect(formatActionError({}, 'Fallback reason')).toBe('Fallback reason')
    expect(formatActionError(null, 'Fallback reason')).toBe('Fallback reason')
  })

  it('preserves sentinel error keywords while stripping stack traces and plain-object noise', () => {
    const authMsg = formatActionError(
      new Error('RequiresAuth: token expired\nstack backtrace:\n  0: syncify::auth'),
    )
    expect(authMsg).toContain('RequiresAuth')
    expect(authMsg).not.toContain('stack backtrace')

    const sourceMsg = formatActionError({
      message: 'SourceIdentityMissing: no provider match\n    at playTrack (FavoritesView.vue:365:5)',
    })
    expect(sourceMsg).toContain('SourceIdentityMissing')
    expect(sourceMsg).not.toContain('FavoritesView.vue')

    const sessionMsg = formatActionError(new Error('HTTP 401 Unauthorized: session expired'))
    expect(/token|credential|auth|unauthori[sz]ed|401|expired|login/i.test(sessionMsg)).toBe(true)
  })

  it('emits a persistent error toast with retry action, logs diagnostics, and supports history retry', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const retry = vi.fn().mockResolvedValue(undefined)

    const result = reportActionError({
      title: 'Could not enrich metadata',
      error: new Error('MusicBrainz rate limited'),
      context: 'Failed to enrich metadata:',
      retry,
    })

    const { toasts, history, runHistoryAction } = useToast()
    expect(result.message).toBe('MusicBrainz rate limited')
    expect(errorSpy).toHaveBeenCalledWith('Failed to enrich metadata:', expect.any(Error))

    expect(toasts.value).toHaveLength(1)
    expect(toasts.value[0].type).toBe('error')
    expect(toasts.value[0].title).toBe('Could not enrich metadata')
    expect(toasts.value[0].description).toBe('MusicBrainz rate limited')
    expect(toasts.value[0].duration).toBe(0)
    expect(toasts.value[0].autoDismiss).toBe(false)
    expect(toasts.value[0].actions?.[0]).toMatchObject({
      label: 'Retry',
      kind: 'retry',
      primary: true,
    })

    await toasts.value[0].actions?.[0].handler()
    expect(retry).toHaveBeenCalledTimes(1)

    expect(history.value).toHaveLength(1)
    expect(history.value[0].actionKind).toBe('retry')
    expect(runHistoryAction(history.value[0].id)).toBe(true)
    expect(retry).toHaveBeenCalledTimes(2)

    reportActionError({
      title: 'Could not update download concurrency',
      error: 'Invalid concurrency',
      context: 'Failed to set worker live concurrency:',
      logLevel: 'warn',
    })
    expect(warnSpy).toHaveBeenCalledWith('Failed to set worker live concurrency:', 'Invalid concurrency')

    errorSpy.mockRestore()
    warnSpy.mockRestore()
  })

  it('classifies SourceIdentityMissing errors and displays standard or fallback error toasts', () => {
    const missingErr = new Error('SourceIdentityMissing: track has no source\n    at play (View.vue:1:1)')
    expect(isSourceIdentityMissing(missingErr)).toBe(true)
    expect(isSourceIdentityMissing(new Error('Network offline'))).toBe(false)

    const missingResult = reportSourceAwareError({
      error: missingErr,
      fallbackTitle: 'Playback error',
      missingSourceMessage: 'This track has no available streaming provider source.',
    })
    expect(missingResult.isSourceIdentityMissing).toBe(true)
    expect(missingResult.message).toBe('This track has no available streaming provider source.')

    const fallbackResult = reportSourceAwareError({
      error: new Error('Backend timeout\nstack backtrace:\n  0: rust_begin_unwind'),
      fallbackTitle: 'Failed to queue tracks',
    })
    expect(fallbackResult.isSourceIdentityMissing).toBe(false)
    expect(fallbackResult.message).toBe('Backend timeout')

    const { toasts } = useToast()
    expect(toasts.value).toHaveLength(2)
    expect(toasts.value[0]).toMatchObject({
      type: 'error',
      title: 'Failed to queue tracks',
      description: 'Backend timeout',
    })
    expect(toasts.value[1]).toMatchObject({
      type: 'error',
      title: 'Source identity missing',
      description: 'This track has no available streaming provider source.',
    })
  })
})

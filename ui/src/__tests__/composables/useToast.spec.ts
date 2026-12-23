/**
 * Unit tests for useToast composable (TASK-28)
 * Tests auto-dismiss, pauseToast, and resumeToast timing logic.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { useToast, MAX_VISIBLE_TOASTS } from '@/composables/useToast'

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

import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { useToast } from '@/composables/useToast'
import { planDownloadNotification, planSyncNotification, downloadPopupAllowed } from '@/composables/useNotificationListener'

function reset() {
  const { clearAllHistory, toasts, dismiss } = useToast()
  clearAllHistory()
  toasts.value.slice().forEach(t => dismiss(t.id))
}

describe('audit toasts', () => {
  beforeEach(() => { vi.useFakeTimers(); reset() })
  afterEach(() => vi.useRealTimers())

  it('X-26 an error is pushed off screen by three successes', () => {
    const { error, success, toasts } = useToast()
    const id = error('Download failed', 'Timeout')
    success('a'); success('b'); success('c')
    expect(toasts.value.some(t => t.id === id)).toBe(false)
  })

  it('X-25 a grouped error is replaced by a later info and auto-dismissed', () => {
    const { notify, toasts } = useToast()
    notify({ type: 'error', title: 'Download worker crashed', category: 'system', critical: true, batchKey: 'system:worker' })
    notify({ type: 'info', title: 'Worker notice', category: 'system', critical: true, batchKey: 'system:worker' })
    vi.advanceTimersByTime(6000)
    expect(toasts.value.length).toBe(0)
  })

  it('X-25b warning then error with same key: hover in/out dismisses the error at once', () => {
    const { notify, toasts, pauseToast, resumeToast } = useToast()
    notify({ type: 'warning', title: 'Worker restarted', category: 'system', critical: true, batchKey: 'system:worker' })
    notify({ type: 'error', title: 'Worker fatal', category: 'system', critical: true, batchKey: 'system:worker' })
    const t = toasts.value[0]
    expect(t.type).toBe('error')
    pauseToast(t.id); resumeToast(t.id)
    expect(toasts.value.length).toBe(0)
  })

  it('X-27 a grouped toast closes while hovered when a new event arrives', () => {
    const { notify, toasts, pauseToast } = useToast()
    notify({ type: 'success', title: 'Downloaded', category: 'download', critical: true, batchKey: 'download:completed' })
    pauseToast(toasts.value[0].id)
    notify({ type: 'success', title: 'Downloaded', category: 'download', critical: true, batchKey: 'download:completed' })
    vi.advanceTimersByTime(5000)
    expect(toasts.value.length).toBe(0)
  })

  it('X-24 auth download failure is not allowed on /downloads', () => {
    const plan = planDownloadNotification('error', { status: 'requires_auth', queue_id: 1 })
    expect(plan.batchKey).toBe('download:failed')
    expect(downloadPopupAllowed(plan, '/downloads')).toBe(false)
  })

  it('X-28 sync failures are not critical (popup off by default)', () => {
    expect(planSyncNotification().critical).toBe(false)
  })
})

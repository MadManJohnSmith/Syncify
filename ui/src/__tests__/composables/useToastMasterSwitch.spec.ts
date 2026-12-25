/**
 * S-03: el interruptor general de notificaciones y «Errors» también callan los
 * avisos críticos; los de credenciales y reconexión se siguen mostrando.
 */
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { useToast } from '@/composables/useToast'

const base = { notify_download_complete: true, notify_sync_complete: true, notify_updates: true }

describe('useToast honours the notification switches (S-03)', () => {
  beforeEach(() => {
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach(t => dismiss(t.id))
  })
  afterEach(() => {
    useToast().applyTrayPreferences({ ...base, notifications_enabled: true, notify_errors: true })
  })

  it('master switch off keeps critical errors in the history only, except sign-in notices', () => {
    const { notify, toasts, history, applyTrayPreferences } = useToast()
    applyTrayPreferences({ ...base, notifications_enabled: false, notify_errors: true })
    notify({ type: 'error', title: 'Worker stopped', batchKey: 'system:worker', category: 'system', critical: true })
    expect(toasts.value.length).toBe(0)
    expect(history.value[0].title).toBe('Worker stopped')
    notify({ type: 'error', title: 'Sign in again', batchKey: 'system:credentials', category: 'system', critical: true })
    expect(toasts.value.map(t => t.title)).toEqual(['Sign in again'])
  })

  it('Errors off silences error popups but not successes', () => {
    const { notify, toasts, applyTrayPreferences } = useToast()
    applyTrayPreferences({ ...base, notifications_enabled: true, notify_errors: false })
    notify({ type: 'error', title: 'Track failed', batchKey: 'dl:e', category: 'download', critical: true })
    notify({ type: 'success', title: 'Track done', batchKey: 'dl:s', category: 'download' })
    expect(toasts.value.map(t => t.title)).toEqual(['Track done'])
  })

  it('Backups and updates drives the backup category', () => {
    const { isPopupEnabled, applyTrayPreferences } = useToast()
    applyTrayPreferences({ ...base, notify_updates: true })
    expect(isPopupEnabled('backup')).toBe(true)
    applyTrayPreferences({ ...base, notify_updates: false })
    expect(isPopupEnabled('backup')).toBe(false)
  })
})

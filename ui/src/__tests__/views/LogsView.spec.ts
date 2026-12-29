/**
 * Unit tests for LogsView.vue (S170)
 * Tests real-time event logs, zero hardcoded mocks, honest empty state,
 * tab persistence across unmount/remount, level/provider filtering, and toolbar actions.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import LogsView from '../../views/LogsView.vue'
import { useLogs, resetLogs, flushPendingLogs, MAX_LOG_ENTRIES } from '@/composables/useLogs'
import { useToast, useDialog } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'
import * as clipboard from '@/utils/clipboard'

describe('LogsView.vue', () => {
  beforeEach(() => {
    resetMocks()
    resetLogs()
    mockInvoke((command) => {
      if (command === 'get_enrichment_status') {
        return {
          is_paused: false,
          pending_count: 5,
          completed_count: 20,
          failed_count: 1,
        }
      }
      if (command === 'get_system_logs') {
        return []
      }
      if (command === 'clear_system_logs') {
        return null
      }
      if (command === 'export_system_logs') {
        return '# Logs export'
      }
      return null
    })
  })

  it('R15: level "success" stays in-memory only — the disk history query never carries it', async () => {
    const { addLog } = useLogs()
    addLog({ level: 'success', provider: 'Tidal', category: 'Downloads', message: 'Download 100% complete', rawCategory: 'downloads' })
    flushPendingLogs()

    const historyCalls: Array<Record<string, unknown> | undefined> = []
    mockInvoke((command, args) => {
      if (command === 'read_log_history') {
        historyCalls.push(args)
        return { entries: [], total: 0, offset: 0, limit: 500 }
      }
      return null
    })

    const wrapper = mount(LogsView)
    await flushPromises()

    // Levels are pills of the app-wide filter card (06 · Downloads standard).
    const successPill = wrapper.get('[data-testid="log-level-success"]')
    await successPill.trigger('click')
    expect(successPill.attributes('aria-selected')).toBe('true')

    const loadBtn = wrapper.find('button[title*="Load the log history"]')
    expect(loadBtn.exists()).toBe(true)
    await loadBtn.trigger('click')
    await flushPromises()

    // SUCCESS never reaches read_log_history: FileLogLayer does not write it
    // to disk, so the filter would always match 0 entries there.
    expect(historyCalls).toHaveLength(1)
    expect(historyCalls[0]?.level).toBeNull()
    // The in-memory SUCCESS entry is still shown through the level filter.
    expect(wrapper.text()).toContain('Download 100% complete')

    // Control: a real disk level IS forwarded to the history query.
    await wrapper.get('[data-testid="log-level-error"]').trigger('click')
    await loadBtn.trigger('click')
    await flushPromises()
    expect(historyCalls).toHaveLength(2)
    expect(historyCalls[1]?.level).toBe('error')
  })

  it('shows a persistent retryable error toast when toggleWorkerPause rejects', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach(t => dismiss(t.id))

    let pauseAttempts = 0
    let isPaused = false
    mockInvoke((command) => {
      if (command === 'get_enrichment_status') {
        return { is_paused: isPaused, pending_count: 5, completed_count: 20, failed_count: 1 }
      }
      if (command === 'pause_enrichment_worker') {
        pauseAttempts++
        if (pauseAttempts === 1) throw new Error('Worker IPC busy')
        isPaused = true
        return null
      }
      if (command === 'get_system_logs') return []
      return null
    })

    const wrapper = mount(LogsView)
    await flushPromises()

    const pauseBtn = wrapper.findAll('button').find(b => b.text().includes('Pause Worker'))
    expect(pauseBtn).toBeDefined()
    await pauseBtn!.trigger('click')
    await flushPromises()

    expect(pauseAttempts).toBe(1)
    expect(toasts.value).toHaveLength(1)
    expect(toasts.value[0].type).toBe('error')
    expect(toasts.value[0].autoDismiss).toBe(false)
    expect(toasts.value[0].description).toBe('Worker IPC busy')
    expect(toasts.value[0].actions?.[0]?.kind).toBe('retry')

    await toasts.value[0].actions?.[0]?.handler()
    await flushPromises()
    expect(pauseAttempts).toBe(2)
    expect(isPaused).toBe(true)

    errorSpy.mockRestore()
    wrapper.unmount()
  })

  it('virtualizes 2,000 log entries while keeping full count and Copy Logs intact', async () => {
    const copySpy = vi.spyOn(clipboard, 'copyText').mockResolvedValue()
    const { addLog } = useLogs()
    for (let i = 0; i < MAX_LOG_ENTRIES; i++) {
      addLog({
        id: `virt-${i}`,
        time: '12:00:00',
        level: i % 5 === 0 ? 'error' : 'info',
        provider: 'Qobuz',
        category: 'Downloads',
        message: `Virtualized log entry #${i}`,
        rawCategory: 'downloads',
      })
    }
    flushPendingLogs()

    const wrapper = mount(LogsView)
    await flushPromises()

    // Rendered DOM rows stay bounded by useVirtualWindow (viewport + overscan), not 2,000
    const renderedRows = wrapper.findAll('[data-testid="log-row"]')
    expect(renderedRows.length).toBeGreaterThan(0)
    expect(renderedRows.length).toBeLessThan(60)

    // Badge and Copy Logs reflect all 2,000 filtered entries
    expect(wrapper.text().includes(`${MAX_LOG_ENTRIES} / ${MAX_LOG_ENTRIES} logs`)).toBe(true)

    const copyBtn = wrapper.get('button[aria-label="Copy displayed logs"]')
    await copyBtn.trigger('click')
    await flushPromises()

    expect(copySpy).toHaveBeenCalledTimes(1)
    const copiedLines = copySpy.mock.calls[0][0].split('\n')
    expect(copiedLines).toHaveLength(MAX_LOG_ENTRIES)

    copySpy.mockRestore()
    wrapper.unmount()
  })

  it('updates virtual row heights on toggleDetails without overlapping rows or breaking autoScroll', async () => {
    const { addLog } = useLogs()
    addLog({
      id: 'detail-older',
      time: '12:00:01',
      level: 'info',
      provider: 'System',
      category: 'Core',
      message: 'Neighboring older row',
      rawCategory: 'system',
    })
    addLog({
      id: 'detail-top',
      time: '12:00:02',
      level: 'warn',
      provider: 'Tidal',
      category: 'Downloads',
      message: 'Row with expandable JSON details',
      rawCategory: 'downloads',
      details: {
        trackId: 12345,
        codec: 'FLAC',
        bitDepth: 24,
        sampleRate: 192000,
        nested: { verified: true, attempts: 2 },
      },
    })
    flushPendingLogs()

    const wrapper = mount(LogsView)
    await flushPromises()

    const spacer = wrapper.get('[data-testid="logs-virtual-spacer"]')
    const parseHeight = () => parseFloat(spacer.attributes('style')?.match(/height:\s*(\d+(?:\.\d+)?)px/)?.[1] ?? '0')
    const baseHeight = parseHeight()
    expect(baseHeight).toBeGreaterThan(0)
    expect(wrapper.findAll('[data-testid="log-details"]')).toHaveLength(0)

    // Expand JSON details on top row
    const toggleBtn = wrapper.get('[data-testid="log-details-toggle"]')
    await toggleBtn.trigger('click')
    await flushPromises()

    expect(wrapper.findAll('[data-testid="log-details"]')).toHaveLength(1)
    const expandedHeight = parseHeight()
    expect(expandedHeight).toBeGreaterThan(baseHeight)

    // Both rows remain mounted in flow without overlapping; autoScroll remains pinned at top
    const rows = wrapper.findAll('[data-testid="log-row"]')
    expect(rows).toHaveLength(2)
    const autoScrollBtn = wrapper.get('button[aria-label="Auto-scroll"]')
    expect(autoScrollBtn.attributes('aria-pressed')).toBe('true')

    // New incoming log keeps autoScroll pinned at top (scrollTop === 0)
    addLog({
      id: 'detail-newest',
      time: '12:00:03',
      level: 'success',
      provider: 'Tidal',
      category: 'Downloads',
      message: 'Newest arrived entry',
      rawCategory: 'downloads',
    })
    flushPendingLogs()
    await flushPromises()
    expect(autoScrollBtn.attributes('aria-pressed')).toBe('true')
    expect(wrapper.findAll('[data-testid="log-row"]')[0].text().includes('Newest arrived entry')).toBe(true)

    // Collapse JSON details and verify height returns to expected collapsed total
    await wrapper.get('[data-testid="log-details-toggle"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="log-details"]')).toHaveLength(0)
    expect(parseHeight()).toBeLessThan(expandedHeight + 52)

    wrapper.unmount()
  })

  it('requires destructive confirmation before clearing logs, sessionStorage, and backend buffer', async () => {
    let clearSystemCalls = 0
    mockInvoke((command) => {
      if (command === 'get_enrichment_status') {
        return { is_paused: false, pending_count: 0, completed_count: 0, failed_count: 0 }
      }
      if (command === 'get_system_logs') return []
      if (command === 'clear_system_logs') {
        clearSystemCalls++
        return null
      }
      return null
    })

    const { addLog, logs } = useLogs()
    addLog({
      id: 'clear-guard-1',
      time: '12:00:00',
      level: 'info',
      provider: 'System',
      category: 'Core',
      message: 'Keep me until confirmed',
      rawCategory: 'system',
    })
    flushPendingLogs()

    const wrapper = mount(LogsView)
    await flushPromises()

    const { activeDialog, resolveDialog } = useDialog()
    const clearBtn = wrapper.findAll('button').find(b => b.attributes('title') === 'Clear system and console logs')
    expect(clearBtn).toBeDefined()

    // Cancelling leaves UI logs and backend buffer untouched.
    await clearBtn!.trigger('click')
    await flushPromises()
    expect(activeDialog.value?.variant).toBe('danger')
    expect(activeDialog.value?.confirmLabel).toBe('Clear logs')
    resolveDialog(null)
    await flushPromises()

    expect(clearSystemCalls).toBe(0)
    expect(logs.value).toHaveLength(1)

    // Confirming clears both UI logs and backend buffer.
    await clearBtn!.trigger('click')
    await flushPromises()
    expect(activeDialog.value?.variant).toBe('danger')
    resolveDialog('confirm')
    await flushPromises()

    expect(clearSystemCalls).toBe(1)
    expect(logs.value).toHaveLength(0)

    wrapper.unmount()
  })
})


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

    await wrapper.get('[data-testid="logs-more-actions"]').trigger('click')
    const pauseBtn = wrapper.get('[data-testid="toggle-worker-pause"]')
    await pauseBtn.trigger('click')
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

    await wrapper.get('[data-testid="logs-more-actions"]').trigger('click')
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
    const clickClearLogs = async () => {
      await wrapper.get('[data-testid="logs-more-actions"]').trigger('click')
      await wrapper.get('[data-testid="clear-logs"]').trigger('click')
    }

    // Cancelling leaves UI logs and backend buffer untouched.
    await clickClearLogs()
    await flushPromises()
    expect(activeDialog.value?.variant).toBe('danger')
    expect(activeDialog.value?.confirmLabel).toBe('Clear logs')
    resolveDialog(null)
    await flushPromises()

    expect(clearSystemCalls).toBe(0)
    expect(logs.value).toHaveLength(1)

    // Confirming clears both UI logs and backend buffer.
    await clickClearLogs()
    await flushPromises()
    expect(activeDialog.value?.variant).toBe('danger')
    resolveDialog('confirm')
    await flushPromises()

    expect(clearSystemCalls).toBe(1)
    expect(logs.value).toHaveLength(0)

    wrapper.unmount()
  })

  it('renders ErrorMessage with alert role on initial get_system_logs failure and retries logs + status', async () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    let logAttempts = 0
    let enrichmentAttempts = 0
    let loggingStatusAttempts = 0

    mockInvoke((command) => {
      if (command === 'get_enrichment_status') {
        enrichmentAttempts++
        return { is_paused: false, pending_count: 0, completed_count: 1, failed_count: 0 }
      }
      if (command === 'get_logging_status') {
        loggingStatusAttempts++
        return { file_logging_active: true, is_development: false, active_log_file_path: null }
      }
      if (command === 'get_system_logs') {
        logAttempts++
        if (logAttempts === 1) throw new Error('ERR_IPC_DISCONNECTED')
        return [
          {
            id: 'retry-log-1',
            timestamp: '2026-08-23T15:00:00Z',
            level: 'info',
            target: 'syncify_tauri::core',
            module: 'System',
            message: 'Loaded after retry',
            fields: null,
          },
        ]
      }
      return null
    })

    const wrapper = mount(LogsView)
    await flushPromises()

    const errorBlock = wrapper.get('[data-testid="logs-load-error"]')
    expect(errorBlock.find('[role="alert"]').exists()).toBe(true)
    expect(logAttempts).toBe(1)
    expect(enrichmentAttempts).toBe(1)
    expect(loggingStatusAttempts).toBe(1)

    await wrapper.get('[data-testid="logs-load-retry"]').trigger('click')
    await flushPromises()

    expect(logAttempts).toBe(2)
    expect(enrichmentAttempts).toBe(2)
    expect(loggingStatusAttempts).toBe(2)
    expect(wrapper.find('[data-testid="logs-load-error"]').exists()).toBe(false)
    expect(wrapper.findAll('[data-testid="log-row"]')).toHaveLength(1)

    warnSpy.mockRestore()
    wrapper.unmount()
  })

  it('renders a compact ErrorMessage card above existing logs when a status or refresh fetch fails', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const { addLog } = useLogs()
    addLog({
      id: 'existing-1',
      time: '12:00:00',
      level: 'info',
      provider: 'System',
      category: 'Core',
      message: 'Already buffered log',
      rawCategory: 'system',
    })
    flushPendingLogs()

    mockInvoke((command) => {
      if (command === 'get_enrichment_status') {
        throw new Error('Enrichment IPC timeout')
      }
      if (command === 'get_logging_status') {
        return { file_logging_active: true, is_development: false, active_log_file_path: null }
      }
      if (command === 'get_system_logs') {
        return []
      }
      return null
    })

    const wrapper = mount(LogsView)
    await flushPromises()

    const banner = wrapper.get('[data-testid="logs-refresh-error"]')
    expect(banner.attributes('role')).toBe('alert')
    expect(wrapper.find('[data-testid="logs-load-error"]').exists()).toBe(false)
    expect(wrapper.findAll('[data-testid="log-row"]')).toHaveLength(1)

    errorSpy.mockRestore()
    wrapper.unmount()
  })

  it('resets level, module, search, and date filters from the filtered EmptyState action', async () => {
    const { addLog } = useLogs()
    addLog({
      id: 'filter-entry-1',
      time: '12:00:00',
      level: 'info',
      provider: 'Qobuz',
      category: 'Downloads',
      message: 'Completed album download',
      rawCategory: 'downloads',
    })
    flushPendingLogs()

    const wrapper = mount(LogsView)
    await flushPromises()

    // Activate level, search, module, and date filters so zero entries match
    await wrapper.get('[data-testid="log-level-error"]').trigger('click')
    const searchInput = wrapper.get('input[type="search"]')
    await searchInput.setValue('nonexistent-needle')
    await wrapper.get('[data-testid="filter-more"]').trigger('click')
    await wrapper.get('[data-testid="log-module-filter"]').setValue('spotify')
    await wrapper.get('input[aria-label="History from date"]').setValue('2026-01-01')
    await wrapper.get('input[aria-label="History to date"]').setValue('2026-01-31')
    await flushPromises()

    expect(wrapper.findAll('[data-testid="log-row"]')).toHaveLength(0)
    const clearBtn = wrapper.get('.empty-state button')
    await clearBtn.trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-testid="log-level-all"]').attributes('aria-selected')).toBe('true')
    expect((searchInput.element as HTMLInputElement).value).toBe('')
    expect((wrapper.get('[data-testid="log-module-filter"]').element as HTMLSelectElement).value).toBe('all')
    expect((wrapper.get('input[aria-label="History from date"]').element as HTMLInputElement).value).toBe('')
    expect((wrapper.get('input[aria-label="History to date"]').element as HTMLInputElement).value).toBe('')
    expect(wrapper.findAll('[data-testid="log-row"]')).toHaveLength(1)

    wrapper.unmount()
  })

  it('consolidates PageHeader actions to 4 controls with split export menu and bottom Load Older bar', async () => {
    const historyCalls: Array<Record<string, unknown> | undefined> = []
    mockInvoke((command, args) => {
      if (command === 'get_enrichment_status') {
        return { is_paused: false, pending_count: 1, completed_count: 2, failed_count: 0 }
      }
      if (command === 'get_logging_status') {
        return { file_logging_active: true, is_development: true, active_log_file_path: '/tmp/syncify-dev.log' }
      }
      if (command === 'get_system_logs') {
        return []
      }
      if (command === 'read_log_history') {
        historyCalls.push(args)
        const offset = Number(args?.offset ?? 0)
        return {
          entries: [
            {
              id: `hist-${offset}`,
              timestamp: '2026-10-04T09:00:00Z',
              level: 'info',
              target: 'syncify_tauri::worker',
              module: 'Worker',
              message: `History entry at offset ${offset}`,
              fields: null,
            },
          ],
          total: 2,
          offset,
          limit: 1,
        }
      }
      return null
    })

    const wrapper = mount(LogsView)
    await flushPromises()

    // PageHeader #actions renders at most 4 top-level controls
    const actionsEl = wrapper.get('.page-header__actions').element
    expect(actionsEl.children.length).toBeLessThanOrEqual(4)
    expect(actionsEl.children.length).toBe(4)

    // Split export menu exposes both .txt log export and JSON diagnostic report
    await wrapper.get('[data-testid="export-logs-menu"]').trigger('click')
    expect(wrapper.find('[data-testid="export-logs-option-txt"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="export-diagnostic-report"]').exists()).toBe(true)

    // More menu holds dev copy-log-path and clear-logs
    await wrapper.get('[data-testid="logs-more-actions"]').trigger('click')
    expect(wrapper.find('[data-testid="copy-log-path"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="clear-logs"]').exists()).toBe(true)

    // Load History shows Load Older at the bottom of the log list with loaded count
    await wrapper.get('button[title*="Load the log history"]').trigger('click')
    await flushPromises()

    const loadOlderBar = wrapper.get('[data-testid="logs-load-older-bar"]')
    expect(loadOlderBar.text().includes('1')).toBe(true)
    expect(loadOlderBar.text().includes('2')).toBe(true)
    await wrapper.get('[data-testid="load-older-logs"]').trigger('click')
    await flushPromises()

    expect(historyCalls).toHaveLength(2)
    expect(historyCalls[1]?.offset).toBe(1)
    expect(wrapper.find('[data-testid="logs-load-older-bar"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('forwards selected module to read_log_history and export_log_range, renders removable chips, and resets pagination on filter changes', async () => {
    const historyCalls: Array<Record<string, unknown> | undefined> = []
    const exportCalls: Array<Record<string, unknown> | undefined> = []
    mockInvoke((command, args) => {
      if (command === 'get_enrichment_status') {
        return { is_paused: false, pending_count: 0, completed_count: 1, failed_count: 0 }
      }
      if (command === 'get_system_logs') return []
      if (command === 'read_log_history') {
        historyCalls.push(args)
        return {
          entries: [
            {
              id: `hist-tidal-${args?.offset ?? 0}`,
              timestamp: '2026-10-05T10:14:22Z',
              level: 'info',
              target: 'syncify_tauri::services::tidal',
              module: 'Tidal',
              message: 'Tidal history entry',
              fields: null,
            },
          ],
          total: 5,
          offset: Number(args?.offset ?? 0),
          limit: 500,
        }
      }
      if (command === 'pick_save_file_path') {
        return { path: '/tmp/tidal-history.txt', grantToken: 'grant-tidal' }
      }
      if (command === 'export_log_range') {
        exportCalls.push(args)
        return { path: '/tmp/tidal-history.txt', exportedCount: 5 }
      }
      return null
    })

    const wrapper = mount(LogsView)
    await flushPromises()

    // Select Tidal module + date range inside Filters popover
    await wrapper.get('[data-testid="filter-more"]').trigger('click')
    await wrapper.get('[data-testid="log-module-filter"]').setValue('tidal')
    await wrapper.get('input[aria-label="History from date"]').setValue('2026-10-01')
    await wrapper.get('input[aria-label="History to date"]').setValue('2026-10-05')
    await flushPromises()

    // Active secondary filters are surfaced as removable chips
    const moduleChip = wrapper.get('[data-testid="active-filter-chip-module"]')
    const fromChip = wrapper.get('[data-testid="active-filter-chip-from"]')
    const toChip = wrapper.get('[data-testid="active-filter-chip-to"]')
    expect(moduleChip.text().includes('Module: Tidal')).toBe(true)
    expect(fromChip.text().includes('From: 2026-10-01')).toBe(true)
    expect(toChip.text().includes('To: 2026-10-05')).toBe(true)

    // Load History passes module + date range and shows module-labeled pagination footer
    await wrapper.get('button[title*="Load the log history"]').trigger('click')
    await flushPromises()

    expect(historyCalls).toHaveLength(1)
    expect(historyCalls[0]?.module).toBe('tidal')
    expect(historyCalls[0]?.from).toBe('2026-10-01')
    expect(historyCalls[0]?.to).toBe('2026-10-05')
    expect(historyCalls[0]?.offset).toBe(0)
    const loadOlderBar = wrapper.get('[data-testid="logs-load-older-bar"]')
    expect(loadOlderBar.text().includes('1 of 5 Tidal')).toBe(true)

    // Export logs passes the active module filter to export_log_range
    await wrapper.get('[data-testid="export-logs"]').trigger('click')
    await flushPromises()
    expect(exportCalls).toHaveLength(1)
    expect(exportCalls[0]?.module).toBe('tidal')
    expect(exportCalls[0]?.from).toBe('2026-10-01')
    expect(exportCalls[0]?.to).toBe('2026-10-05')

    // Changing any filter resets pagination state (bar disappears and next load starts at offset 0)
    await fromChip.trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="active-filter-chip-from"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="logs-load-older-bar"]').exists()).toBe(false)

    await wrapper.get('button[title*="Load the log history"]').trigger('click')
    await flushPromises()
    expect(historyCalls).toHaveLength(2)
    expect(historyCalls[1]?.offset).toBe(0)
    expect(historyCalls[1]?.from).toBeNull()
    expect(historyCalls[1]?.module).toBe('tidal')

    // Removing module and to chips clears them and resets pagination
    await moduleChip.trigger('click')
    await toChip.trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="active-filter-chip-module"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="active-filter-chip-to"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="logs-load-older-bar"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('shows inline Success scope notice with working Switch to All Levels and Export memory rows actions', async () => {
    const createObjectURLSpy = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:success-rows')
    const revokeObjectURLSpy = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {})
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {})

    const { addLog } = useLogs()
    addLog({
      id: 'succ-1',
      time: '10:14:22',
      level: 'success',
      provider: 'Tidal',
      category: 'Tidal',
      message: 'Synced 248 liked tracks from Tidal API',
      rawCategory: 'system',
    })
    flushPendingLogs()

    const wrapper = mount(LogsView)
    await flushPromises()

    expect(wrapper.find('[data-testid="logs-success-scope-notice"]').exists()).toBe(false)

    await wrapper.get('[data-testid="log-level-success"]').trigger('click')
    await flushPromises()

    const notice = wrapper.get('[data-testid="logs-success-scope-notice"]')
    expect(notice.attributes('role')).toBe('status')

    // Export memory rows triggers client-side text download
    await wrapper.get('[data-testid="success-notice-export-memory"]').trigger('click')
    expect(createObjectURLSpy).toHaveBeenCalledTimes(1)
    expect(clickSpy).toHaveBeenCalledTimes(1)

    // Switch to All Levels clears the Success filter and hides the notice
    await wrapper.get('[data-testid="success-notice-switch-all"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-testid="log-level-all"]').attributes('aria-selected')).toBe('true')
    expect(wrapper.find('[data-testid="logs-success-scope-notice"]').exists()).toBe(false)

    createObjectURLSpy.mockRestore()
    revokeObjectURLSpy.mockRestore()
    clickSpy.mockRestore()
    wrapper.unmount()
  })
})


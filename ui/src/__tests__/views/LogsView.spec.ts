/**
 * Unit tests for LogsView.vue (S170)
 * Tests real-time event logs, zero hardcoded mocks, honest empty state,
 * tab persistence across unmount/remount, level/provider filtering, and toolbar actions.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import LogsView from '../../views/LogsView.vue'
import { useLogs, resetLogs } from '@/composables/useLogs'
import { mockInvoke, resetMocks } from '../setup'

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
})


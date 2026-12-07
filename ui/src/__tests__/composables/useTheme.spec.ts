import { describe, it, expect, beforeEach } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { runInNewContext } from 'node:vm'
import { mount } from '@vue/test-utils'
import {
  useTheme,
  STANDARD_THEMES,
  SERVICE_THEMES,
  THEMES,
  STORAGE_KEY,
  DYNAMIC_COVER_KEY,
  isServiceTheme,
} from '@/composables/useTheme'
import SettingsAppearance from '@/views/settings/SettingsAppearance.vue'
import { mockInvoke, resetMocks } from '../setup'

describe('useTheme composable and appearance settings (G-02, AJ-05, AJ-06)', () => {
  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    delete document.documentElement.dataset.theme
    delete document.documentElement.dataset.dynamicCover
  })

  it('AJ-05 & Persistence: setting a service theme updates DOM, localStorage and invokes save_setting', async () => {
    const invokeCalls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
    mockInvoke((cmd, args) => {
      invokeCalls.push({ cmd, args })
      return {}
    })

    const { setTheme, current } = useTheme()
    setTheme('spotify')

    expect(current.value).toBe('spotify')
    expect(document.documentElement.dataset.theme).toBe('spotify')
    expect(localStorage.getItem(STORAGE_KEY)).toBe('spotify')

    const saveCall = invokeCalls.find(
      c => c.cmd === 'save_setting' && c.args?.key === STORAGE_KEY,
    )
    expect(saveCall).toBeDefined()
    expect(saveCall?.args?.value).toBe('spotify')
  })

  it('Persistence: syncFromBackend restores theme and dynamic cover from SQLite KV store', async () => {
    mockInvoke((cmd, args) => {
      if (cmd === 'get_kv_settings') {
        const keys = (args?.keys as string[]) || []
        const res: Record<string, string> = {}
        if (keys.includes(STORAGE_KEY)) res[STORAGE_KEY] = 'tidal'
        if (keys.includes(DYNAMIC_COVER_KEY)) res[DYNAMIC_COVER_KEY] = 'true'
        return res
      }
      return {}
    })

    const { syncFromBackend, current, dynamicCoverEnabled } = useTheme()
    await syncFromBackend()

    expect(current.value).toBe('tidal')
    expect(document.documentElement.dataset.theme).toBe('tidal')
    expect(localStorage.getItem(STORAGE_KEY)).toBe('tidal')

    expect(dynamicCoverEnabled.value).toBe(true)
    expect(document.documentElement.dataset.dynamicCover).toBe('true')
    expect(localStorage.getItem(DYNAMIC_COVER_KEY)).toBe('true')
  })
})

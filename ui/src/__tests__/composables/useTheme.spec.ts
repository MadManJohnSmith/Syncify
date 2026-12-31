import { describe, it, expect, beforeEach } from 'vitest'
import {
  useTheme,
  STORAGE_KEY,
  DYNAMIC_COVER_KEY,
} from '@/composables/useTheme'
import {
  useTint,
  TINT_STORAGE_KEY,
  DEFAULT_TINT_INTENSITY,
} from '@/composables/useTint'
import { mockInvoke, resetMocks } from '../setup'

describe('useTheme composable and appearance settings (G-02, AJ-05, AJ-06)', () => {
  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    delete document.documentElement.dataset.theme
    delete document.documentElement.dataset.dynamicCover
    document.documentElement.style.removeProperty('--tint-k')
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

  it('resets theme and dynamic cover to canonical defaults when backend keys are missing or invalid', async () => {
    const { setTheme, setDynamicCover, syncFromBackend, current, dynamicCoverEnabled } = useTheme()
    mockInvoke(() => ({}))

    setTheme('camaleon')
    setDynamicCover(true)
    expect(localStorage.getItem(STORAGE_KEY)).toBe('camaleon')
    expect(localStorage.getItem(DYNAMIC_COVER_KEY)).toBe('true')

    // Missing keys in backend KV store
    mockInvoke((cmd) => (cmd === 'get_kv_settings' ? {} : null))
    expect(await syncFromBackend()).toBe(true)

    expect(current.value).toBe('syncify')
    expect(document.documentElement.dataset.theme).toBe('syncify')
    expect(localStorage.getItem(STORAGE_KEY)).toBe('syncify')
    expect(dynamicCoverEnabled.value).toBe(false)
    expect(document.documentElement.dataset.dynamicCover).toBe('false')
    expect(localStorage.getItem(DYNAMIC_COVER_KEY)).toBe('false')

    // Invalid keys in backend KV store
    setTheme('riso')
    setDynamicCover(true)
    mockInvoke((cmd) =>
      cmd === 'get_kv_settings'
        ? { [STORAGE_KEY]: 'not-a-theme', [DYNAMIC_COVER_KEY]: 'invalid' }
        : null,
    )
    expect(await syncFromBackend()).toBe(true)

    expect(current.value).toBe('syncify')
    expect(document.documentElement.dataset.theme).toBe('syncify')
    expect(localStorage.getItem(STORAGE_KEY)).toBe('syncify')
    expect(dynamicCoverEnabled.value).toBe(false)
    expect(document.documentElement.dataset.dynamicCover).toBe('false')
    expect(localStorage.getItem(DYNAMIC_COVER_KEY)).toBe('false')
  })

  it('useTint persists syncify.tint to SQLite and falls back to 1 when missing or invalid', async () => {
    const saved: Array<{ key: string; value: string }> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'save_setting') {
        saved.push({ key: String(args?.key), value: String(args?.value) })
        return null
      }
      if (cmd === 'get_kv_settings') {
        return { [TINT_STORAGE_KEY]: '0.45' }
      }
      return null
    })

    const { tintIntensity, setTintIntensity, syncFromBackend } = useTint()
    setTintIntensity(0.45)

    expect(tintIntensity.value).toBe(0.45)
    expect(document.documentElement.style.getPropertyValue('--tint-k')).toBe('0.45')
    expect(localStorage.getItem(TINT_STORAGE_KEY)).toBe('0.45')
    expect(saved).toContainEqual({ key: TINT_STORAGE_KEY, value: '0.45' })

    // Valid backend value restores cleanly
    expect(await syncFromBackend()).toBe(true)
    expect(tintIntensity.value).toBe(0.45)

    // Missing backend key overwrites stale localStorage and resets to default (1)
    mockInvoke((cmd) => (cmd === 'get_kv_settings' ? {} : null))
    expect(await syncFromBackend()).toBe(true)

    expect(tintIntensity.value).toBe(DEFAULT_TINT_INTENSITY)
    expect(document.documentElement.style.getPropertyValue('--tint-k')).toBe('1')
    expect(localStorage.getItem(TINT_STORAGE_KEY)).toBe('1')

    // Invalid backend value also falls back to default (1)
    setTintIntensity(0.25)
    mockInvoke((cmd) => (cmd === 'get_kv_settings' ? { [TINT_STORAGE_KEY]: 'NaN' } : null))
    expect(await syncFromBackend()).toBe(true)

    expect(tintIntensity.value).toBe(DEFAULT_TINT_INTENSITY)
    expect(document.documentElement.style.getPropertyValue('--tint-k')).toBe('1')
    expect(localStorage.getItem(TINT_STORAGE_KEY)).toBe('1')
  })
})

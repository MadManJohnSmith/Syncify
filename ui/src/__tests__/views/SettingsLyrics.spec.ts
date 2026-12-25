/**
 * SettingsLyrics.spec.ts (#761, #762)
 *
 * The three settings that used to be stored and never read now have a defined
 * meaning, and Tidal's own lyrics are switchable. The panel must send the
 * toggled value to the backend and must not offer the retired TTML format.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { emitMockEvent, mockInvoke, resetMocks } from '../setup'
import SettingsLyrics from '@/views/settings/SettingsLyrics.vue'

const baseConfig = {
  id: 1,
  min_sync_level: 'line',
  preferred_language: 'original',
  storage_format: 'ttml',
  auto_fetch_on_import: true,
  retry_failed: true,
  retry_frequency: 'weekly',
  tidal_native_enabled: true,
}

describe('SettingsLyrics', () => {
  let saved: Array<Record<string, unknown>>

  beforeEach(() => {
    resetMocks()
    saved = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_lyrics_providers') return []
      if (cmd === 'get_lyrics_config') return baseConfig
      if (cmd === 'update_lyrics_config') {
        saved.push(args?.config as Record<string, unknown>)
        return args?.config
      }
      return null
    })
  })

  it('turns Tidal native lyrics off and persists it', async () => {
    const wrapper = mount(SettingsLyrics)
    await flushPromises()

    const toggle = wrapper.get('[data-testid="toggle-tidal-native-lyrics"]')
    expect(toggle.attributes('aria-checked')).toBe('true')

    await toggle.trigger('click')
    await flushPromises()

    expect(saved).toHaveLength(1)
    expect(saved[0].tidal_native_enabled).toBe(false)
    expect(wrapper.get('[data-testid="toggle-tidal-native-lyrics"]').attributes('aria-checked')).toBe('false')
  })

  it('does not offer TTML and shows a legacy ttml value as LRC', async () => {
    const wrapper = mount(SettingsLyrics)
    await flushPromises()

    const select = wrapper.findAll('select').find(s => s.html().includes('Database only'))!
    const values = select.findAll('option').map(o => o.attributes('value'))
    expect(values).toEqual(['lrc', 'embedded', 'database'])
    expect((select.element as HTMLSelectElement).value).toBe('lrc')
  })

  it('sends the chosen storage format and the auto-fetch / retry toggles', async () => {
    const wrapper = mount(SettingsLyrics)
    await flushPromises()

    const select = wrapper.findAll('select').find(s => s.html().includes('Database only'))!
    await select.setValue('database')
    await flushPromises()
    expect(saved[saved.length - 1]?.storage_format).toBe('database')

    await wrapper.get('[data-testid="toggle-auto-fetch-lyrics"]').trigger('click')
    await flushPromises()
    expect(saved[saved.length - 1]?.auto_fetch_on_import).toBe(false)

    await wrapper.get('[data-testid="toggle-retry-failed"]').trigger('click')
    await flushPromises()
    expect(saved[saved.length - 1]?.retry_failed).toBe(false)
  })

  it('shows how many tracks the background search has left and hides it when done (#190, #191)', async () => {
    const wrapper = mount(SettingsLyrics)
    await flushPromises()
    const line = () => wrapper.find('[data-testid="lyrics-sweep-progress"]')
    expect(line().exists()).toBe(false)

    emitMockEvent('lyrics-sweep-progress', { running: true, remaining: 12 })
    await flushPromises()
    expect(line().text()).toMatch(/12 tracks left/)

    emitMockEvent('lyrics-sweep-progress', { running: false, remaining: 0 })
    await flushPromises()
    expect(line().exists()).toBe(false)
  })
})

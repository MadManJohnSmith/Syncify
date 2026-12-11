/**
 * Unit tests for SettingsQuality.vue (AQ-01, FS-02)
 * Tests global download-quality ceiling and per-service quality preferences
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsQuality from '../../views/settings/SettingsQuality.vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { mockInvoke, resetMocks } from '../setup'

const mockQualityPreferences = [
  {
    id: 1,
    service_name: 'qobuz',
    max_quality: 'hires',
    preferred_format: 'flac',
    fallback_quality: 'high',
    fallback_format: 'mp3',
  },
  {
    id: 2,
    service_name: 'tidal',
    max_quality: 'lossless',
    preferred_format: 'flac',
    fallback_quality: 'high',
    fallback_format: 'mp3',
  },
  {
    id: 3,
    service_name: 'spotify',
    max_quality: 'high',
    preferred_format: 'mp3',
    fallback_quality: 'normal',
    fallback_format: 'ogg',
  }
]

describe('SettingsQuality.vue (AQ-01, FS-02)', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((command) => {
      if (command === 'get_global_max_quality') return 'lossless'
      if (command === 'set_global_max_quality') return 'high'
      if (command === 'get_quality_preferences') return mockQualityPreferences
      if (command === 'get_available_qualities_for_service') return ['inherit', 'high', 'lossless']
      if (command === 'update_quality_preference') return mockQualityPreferences[0]
      return null
    })
  })

  it('only offers the quality tiers the worker applies, folding legacy aliases', async () => {
    useDownloadSettings().qualityPreferences.value = []
    mockInvoke((command) => {
      if (command === 'get_global_max_quality') return 'any'
      if (command === 'get_quality_preferences') return [
        {
          id: 1,
          service_name: 'tidal',
          max_quality: 'master',
          preferred_format: 'flac',
          fallback_quality: 'high',
          fallback_format: 'mp3',
        },
        {
          id: 2,
          service_name: 'soundcloud',
          max_quality: 'normal',
          preferred_format: 'mp3',
          fallback_quality: 'high',
          fallback_format: 'mp3',
        },
      ]
      if (command === 'get_available_qualities_for_service') return ['inherit', 'high', 'lossless', 'hires']
      if (command === 'update_quality_preference') return null
      return null
    })

    const wrapper = mount(SettingsQuality)
    await flushPromises()

    // El preset global (#759) también ofrece `inherit`; aquí solo cuentan los
    // selectores por servicio.
    const serviceSelects = wrapper.findAll('select').filter(select =>
      select.find('option[value="inherit"]').exists()
      && select.attributes('data-testid') !== 'quality-preset-select'
    )
    expect(serviceSelects).toHaveLength(2)

    for (const select of serviceSelects) {
      const values = select.findAll('option').map(option => option.attributes('value'))
      // Exactly the vocabulary service_max_quality_rank understands, with no
      // alias ("master"/"normal") offered as if it were a separate tier.
      expect(new Set(values)).toEqual(new Set(['inherit', 'high', 'lossless', 'hires']))
    }

    // A stored legacy alias is displayed as the tier the worker actually uses.
    expect((serviceSelects[0]!.element as HTMLSelectElement).value).toBe('hires')
    expect((serviceSelects[1]!.element as HTMLSelectElement).value).toBe('high')

    // `preferred_format` is stored but no worker branch reads it, so the UI no
    // longer offers a "Preferred Format" choice that would be ignored.
    expect(wrapper.text()).not.toContain('Preferred Format')
    expect(wrapper.find('option[value="alac"]').exists()).toBe(false)
  })
})

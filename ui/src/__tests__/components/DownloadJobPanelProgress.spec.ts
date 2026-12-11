/**
 * DownloadJobPanelProgress.spec.ts — velocidad y tiempo restante por trabajo (#795).
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import DownloadJobPanel from '@/components/DownloadJobPanel.vue'
import type { DownloadJob } from '@/api/downloadJobs'

function job(overrides: Partial<DownloadJob> = {}): DownloadJob {
  return {
    id: 7,
    kind: 'album',
    label: 'Album',
    status: 'running',
    allowFallback: 1,
    requestedCount: 10,
    estimatedCount: 10,
    estimatedSizeMb: 0,
    completedCount: 4,
    failedCount: 0,
    skippedCount: 0,
    createdAt: '2026-12-11T10:00:00Z',
    updatedAt: '2026-12-11T10:01:00Z',
    startedAt: '2026-12-11T10:00:00Z',
    completedAt: null,
    ...overrides,
  } as DownloadJob
}

describe('DownloadJobPanel — velocidad y tiempo restante', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    // 4 de 10 pistas en 2 minutos: faltan 6 → 3 minutos al mismo ritmo.
    vi.setSystemTime(new Date('2026-12-11T10:02:00Z'))
  })
  afterEach(() => vi.useRealTimers())

  it('un trabajo en marcha muestra su velocidad y lo que falta al ritmo actual', () => {
    const wrapper = mount(DownloadJobPanel, {
      props: { jobs: [job()], progress: {}, accountLabels: {}, speeds: { 7: 2048 } },
    })
    const stats = wrapper.find('[data-testid="job-speed"]')
    expect(stats.text()).toBe('2.0 MB/s · 3m left')
  })

  it('sin velocidad medida solo muestra el tiempo; sin pistas terminadas no inventa nada', () => {
    const noSpeed = mount(DownloadJobPanel, { props: { jobs: [job()], progress: {}, accountLabels: {} } })
    expect(noSpeed.find('[data-testid="job-speed"]').text()).toBe('3m left')

    const noPace = mount(DownloadJobPanel, {
      props: { jobs: [job({ completedCount: 0 })], progress: {}, accountLabels: {} },
    })
    expect(noPace.find('[data-testid="job-speed"]').exists()).toBe(false)
  })

  it('un trabajo terminado no muestra velocidad', () => {
    const wrapper = mount(DownloadJobPanel, {
      props: { jobs: [job({ status: 'completed', completedCount: 10 })], progress: {}, accountLabels: {}, speeds: { 7: 2048 } },
    })
    expect(wrapper.find('[data-testid="job-speed"]').exists()).toBe(false)
  })
})

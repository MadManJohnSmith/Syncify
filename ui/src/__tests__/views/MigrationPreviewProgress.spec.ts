/**
 * MigrationPreviewProgress.spec.ts
 * #863: a cross-service preview compares thousands of tracks. The review step
 * shows real "compared / total" progress from `migration-preview-progress`,
 * "Next" and "Start Transfer" stay off with a visible reason until the preview
 * is ready, and a failed preview shows its error next to the indicator.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn() }),
  useRoute: () => ({ query: {}, params: {} }),
}))

const statuses = ['spotify', 'qobuz'].map(name => ({
  name,
  connected: true,
  account_email: 'user@example.com',
  library_count: 3,
  favorites_count: 3,
  playlists_count: 0,
  last_synced: null,
  credentials_invalid: false,
}))

const capabilities = ['qobuz', 'spotify'].map(service => ({
  service,
  collections: [{ collection: 'tracks', supported: true }],
}))

const finishedPreview = { total_tracks: 10081, matched_tracks: 9000, unmatched_tracks: 1081, playlists: [] }

/** Backend whose preview_migration is decided by the test (pending, failing or done). */
function backend(preview: () => unknown): void {
  mockInvoke((cmd) => {
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_migration_destinations') return ['qobuz', 'spotify']
    if (cmd === 'get_migration_capabilities') return capabilities
    if (cmd === 'get_accounts') return statuses.map((s, i) => ({
      id: i + 1,
      service_id: i + 1,
      service_name: s.name,
      display_name: `${s.name} account`,
      is_active: true,
    }))
    if (cmd === 'preview_migration') return preview()
    return []
  })
}

const stubs = { transition: true, teleport: true }

function nextButton(wrapper: VueWrapper) {
  const button = wrapper.findAll('button').find(b => b.text().includes('Next'))
  expect(button, 'button "Next" should exist').toBeTruthy()
  return button!
}

async function clickNext(wrapper: VueWrapper): Promise<void> {
  await nextButton(wrapper).trigger('click')
  await flushPromises()
}

/** Source → content → destination → the review step (the preview starts there). */
async function openReviewStep(): Promise<VueWrapper> {
  const wrapper = mount(MigrationView, { global: { stubs } })
  await flushPromises()
  await wrapper.find('[data-service-id="spotify"]').trigger('click')
  await clickNext(wrapper) // -> content
  await clickNext(wrapper) // -> destinations
  await wrapper.find('[data-service-id="qobuz"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // -> review (preview runs)
  expect(wrapper.find('[data-testid="preview-description"]').exists()).toBe(true)
  return wrapper
}

describe('preview progress and Start Transfer gating (#863)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('loading: shows real compared / total, keeps Next off, then turns ready', async () => {
    let finish: (value: unknown) => void = () => {}
    backend(() => new Promise(resolve => { finish = resolve }))
    const wrapper = await openReviewStep()

    // Spinner before the first event: no invented numbers.
    expect(wrapper.find('[data-testid="preview-loading"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="preview-progress-text"]').text()).toBe('Comparing tracks…')
    expect(nextButton(wrapper).attributes('disabled')).toBeDefined()

    emitMockEvent('migration-preview-progress', { compared: 1234, total: 10081, percent: 12.2, eta_seconds: 90 })
    await flushPromises()
    expect(wrapper.find('[data-testid="preview-progress-text"]').text()).toBe('Comparing tracks… 1,234 / 10,081')
    expect(wrapper.find('[data-testid="preview-progress-bar"]').attributes('style')).toContain('width: 12.2%')
    expect(wrapper.find('[data-testid="preview-progress-eta"]').text()).toBe('About 2 min left')
    expect(nextButton(wrapper).attributes('disabled')).toBeDefined()

    finish(finishedPreview)
    await flushPromises()
    expect(wrapper.find('[data-testid="preview-loading"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="preview-error"]').exists()).toBe(false)
    expect(nextButton(wrapper).attributes('disabled')).toBeUndefined()

    // Ready: Start Transfer is on and carries no reason.
    await clickNext(wrapper)
    expect(wrapper.find('[data-testid="start-disabled-reason"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="start-transfer-btn"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.text()).toContain('10081 items previewed')
    wrapper.unmount()
  })

  it('ignores a late progress event once the preview has finished', async () => {
    backend(() => finishedPreview)
    const wrapper = await openReviewStep()
    emitMockEvent('migration-preview-progress', { compared: 5, total: 10081, percent: 0, eta_seconds: 10 })
    await flushPromises()
    expect(wrapper.find('[data-testid="preview-loading"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('error: shows the backend reason next to the indicator and explains why Start is off', async () => {
    backend(() => Promise.reject('No connected qobuz account is available to preview matches'))
    const wrapper = await openReviewStep()

    const error = wrapper.find('[data-testid="preview-error"]')
    expect(error.exists()).toBe(true)
    expect(error.text()).toContain('No connected qobuz account is available to preview matches')
    expect(wrapper.find('[data-testid="preview-loading"]').exists()).toBe(false)

    await clickNext(wrapper)
    const reason = wrapper.find('[data-testid="start-disabled-reason"]')
    expect(reason.exists()).toBe(true)
    expect(reason.text()).toContain('No match preview yet')
    expect(wrapper.find('[data-testid="start-transfer-btn"]').attributes('disabled')).toBeDefined()
    expect(wrapper.text()).toContain('not previewed')
    wrapper.unmount()
  })
})

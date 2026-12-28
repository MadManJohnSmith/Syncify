/**
 * MigrationView — account dropdown labels use the shared identity resolver.
 *
 * The migration account pickers used to print `a.display_name || a.email ||
 * 'Cuenta N'`, which surfaces the raw backend string: an opaque provider id or a
 * `browser_session` placeholder for cookie-only imports. They now render exactly
 * what the Accounts and Settings screens render, so a user can tell which
 * account a migration reads from and writes to.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

const stubs = { transition: true, teleport: true }

const statuses = [
  { name: 'spotify', connected: true, account_email: 'ana@spotify.com', library_count: 10, favorites_count: 8, playlists_count: 2, last_synced: null, credentials_invalid: false },
  { name: 'qobuz', connected: true, account_email: 'ana@qobuz.com', library_count: 5, favorites_count: 5, playlists_count: 0, last_synced: null, credentials_invalid: false },
]

// Two accounts on spotify so the picker has to choose a label for both, plus a qobuz destination account.
const accounts = [
  {
    id: 11,
    service_id: 1,
    service_name: 'spotify',
    display_name: 'Ana Spotify',
    email: 'ana@spotify.com',
    is_active: true,
    last_synced: null,
    created_at: null,
    credentials_invalid: false,
  },
  {
    id: 12,
    service_id: 1,
    service_name: 'spotify',
    // A cookie-only import: no email, and the backend stored the opaque marker
    // the bridge returned when it could not discover a real user.
    display_name: 'browser_session',
    email: null,
    is_active: false,
    last_synced: null,
    created_at: null,
    credentials_invalid: false,
    credential_state: {
      kind: 'cookie',
      has_password: false,
      has_cookie: true,
      has_token: true,
      has_credential: true,
      auto_refreshable: false,
    },
  },
  {
    id: 21,
    service_id: 2,
    service_name: 'qobuz',
    display_name: 'Ana Qobuz',
    email: 'an•••@qobuz.com',
    is_active: true,
    last_synced: null,
    created_at: null,
    credentials_invalid: false,
  },
]

const capabilities = [
  {
    service: 'qobuz',
    collections: [
      { collection: 'tracks', supported: true },
      { collection: 'albums', supported: false },
      { collection: 'artists', supported: false },
      { collection: 'playlists', supported: true },
    ],
  },
]

function backend(extra?: (cmd: string, args?: unknown) => unknown) {
  mockInvoke((cmd, args) => {
    const custom = extra?.(cmd, args)
    if (custom !== undefined) return custom
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz']
    if (cmd === 'get_migration_capabilities') return capabilities
    if (cmd === 'get_migration_history') return []
    if (cmd === 'get_migration_templates') return []
    if (cmd === 'preview_migration') return { total_tracks: 3, matched_tracks: 2, unmatched_tracks: 1, playlists: [] }
    return []
  })
}

async function mountServiceMode() {
  const wrapper = mount(MigrationView, { global: { stubs } })
  await flushPromises()
  await wrapper.find('[data-testid="mode-service-to-service"]').trigger('click')
  await flushPromises()
  // Selecting the source service reveals the source-account picker when the
  // service has more than one account.
  const card = wrapper
    .findAll('button.service-card')
    .find(c => c.attributes('data-service-id') === 'spotify')
  await card!.trigger('click')
  await flushPromises()
  return wrapper
}

describe('MigrationView — account picker identity', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('labels a cookie-only account with the shared placeholder, never a session marker', async () => {
    backend()
    const wrapper = await mountServiceMode()

    const picker = wrapper.find('[data-testid="svc-source-account"]')
    expect(picker.exists()).toBe(true)
    const optionTexts = picker.findAll('option').map(o => o.text())

    expect(optionTexts[0]).toContain('Ana Spotify (an•••@spotify.com)')
    expect(optionTexts[0]).toContain('(active)')
    // The opaque session marker is never shown as an identity.
    expect(optionTexts.join(' ')).not.toContain('browser_session')
    expect(optionTexts[1]).toContain('Identity not provided')
    // And no numeric fallback label either.
    expect(optionTexts.join(' ')).not.toContain('Cuenta 12')

    wrapper.unmount()
  })

  it('uses human-readable account labels in Step 5 review and confirmation checkbox', async () => {
    backend()
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    const next = async () => {
      await wrapper.findAll('button').find(b => b.text().includes('Next'))!.trigger('click')
      await flushPromises()
    }

    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await next()
    await next()
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await next()
    await next()

    const review = wrapper.find('[data-testid="transfer-safety-review"]')
    expect(review.exists()).toBe(true)
    const reviewText = review.text()
    expect(reviewText).toMatch(/Ana Spotify \(an•••@spotify\.com\)/)
    expect(reviewText).toMatch(/Ana Qobuz \(an•••@qobuz\.com\)/)
    expect(reviewText).not.toMatch(/account 11|account 21/)

    const confirmLabel = wrapper.find('[data-testid="confirm-transfer"]').element.parentElement?.textContent ?? ''
    expect(confirmLabel).toMatch(/Ana Qobuz \(an•••@qobuz\.com\)/)
    expect(confirmLabel).not.toMatch(/account 21/)

    wrapper.unmount()
  })

  it('sanitizes legacy Rust Option debug syntax in historical failed and skipped item errors', async () => {
    const historyJob = {
      id: 'job-legacy-errors',
      source_service: 'spotify',
      destination_service: 'qobuz',
      source_account_id: 11,
      destination_account_id: 21,
      source_playlist_ids: null,
      collections: null,
      options: '{}',
      status: 'completed',
      total_items: 2,
      completed_items: 0,
      failed_items: 1,
      skipped_items: 1,
      started_at: null,
      completed_at: null,
      error_message: null,
      created_at: '2026-01-01T00:00:00Z',
    }
    const items = [
      {
        id: 1,
        job_id: 'job-legacy-errors',
        kind: 'track',
        source_track_id: 'tr-1',
        source_track_title: 'Legacy Failed Track',
        source_track_artist: 'Artist A',
        status: 'failed',
        error_message: 'Destination qobuz account Some(21): rate limited',
      },
      {
        id: 2,
        job_id: 'job-legacy-errors',
        kind: 'track',
        source_track_id: 'tr-2',
        source_track_title: 'Legacy Skipped Track',
        source_track_artist: 'Artist B',
        status: 'skipped',
        error_message: 'No match found on qobuz account Some(21)',
      },
    ]

    backend((cmd, args) => {
      if (cmd === 'get_migration_history') return [historyJob]
      if (cmd === 'get_migration_details') return historyJob
      if (cmd === 'get_migration_item_summary') {
        return {
          total: items.length,
          matched: 0,
          failed: items.filter(i => i.status === 'failed').length,
          skipped: items.filter(i => i.status === 'skipped').length,
          manual_matched: 0,
          transferred_by_kind: {},
        }
      }
      if (cmd === 'get_migration_items_page') {
        const filter = (args as { filter?: string } | undefined)?.filter ?? 'all'
        const filtered = filter === 'all' ? items : items.filter(i => i.status === filter)
        return { items: filtered, total: filtered.length, has_more: false }
      }
      if (cmd === 'get_migration_items_by_status') {
        const status = (args as { status?: string } | undefined)?.status
        return status ? items.filter(i => i.status === status) : items
      }
      if (cmd === 'get_migration_journal') return []
      return undefined
    })

    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    const detailsBtn = wrapper.findAll('button').find(b => b.text().includes('Details'))
    expect(detailsBtn).toBeDefined()
    await detailsBtn!.trigger('click')
    await flushPromises()

    const failedToggle = wrapper.findAll('button').find(b => b.text().includes('Failed Tracks'))
    await failedToggle!.trigger('click')
    const skippedToggle = wrapper.findAll('button').find(b => b.text().includes('Skipped Tracks'))
    await skippedToggle!.trigger('click')
    await flushPromises()

    const modalText = wrapper.text()
    expect(modalText).toMatch(/Destination qobuz account: rate limited/)
    expect(modalText).toMatch(/No match found on qobuz account/)
    expect(modalText).not.toMatch(/Some\(21\)/)

    wrapper.unmount()
  })
})

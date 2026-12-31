import { describe, it, expect, beforeEach, vi } from 'vitest'
import { defineComponent, nextTick, ref } from 'vue'
import { flushPromises, mount } from '@vue/test-utils'
import axe from 'axe-core'
import { emitMockEvent, mockInvoke, resetMocks } from '../setup'
import { TauriEvents } from '@/composables/useEventBus'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'

import { BaseModal, DataTable, type DataTableColumn } from '@/components/ui'
import LibraryDuplicatesView from '@/views/LibraryDuplicatesView.vue'
import MigrationView from '@/views/MigrationView.vue'
import AccountsView from '@/views/AccountsView.vue'
import MetadataView from '@/views/MetadataView.vue'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
  useRoute: () => ({ params: {}, query: {} }),
}))

const TABLE_AXE_OPTIONS: axe.RunOptions = {
  runOnly: {
    type: 'rule',
    values: [
      'scope-attr-valid',
      'th-has-data-cells',
      'td-headers-attr',
      'table-duplicate-name',
      'empty-table-header',
      'aria-allowed-attr',
      'aria-allowed-role',
      'aria-required-attr',
      'aria-required-children',
      'aria-required-parent',
      'aria-roles',
      'aria-valid-attr',
      'aria-valid-attr-value',
      'nested-interactive',
    ],
  },
}

async function expectNoTableA11yViolations(container: Element) {
  const results = await axe.run(container, TABLE_AXE_OPTIONS)
  const summary = results.violations.map(
    (v) => `${v.id}: ${v.nodes.map((n) => `${n.html} -> ${n.failureSummary}`).join('; ')}`,
  )
  expect(summary).toEqual([])
}

function assertTableSemantics(
  table: HTMLTableElement,
  expected: {
    captionPattern: RegExp
    colHeaders: string[]
    expectedRowCount: number
    stickyHeader?: boolean
  },
) {
  const caption = table.querySelector(':scope > caption')
  expect(caption).toBeTruthy()
  expect(caption!.textContent?.trim()).toMatch(expected.captionPattern)

  const thead = table.querySelector('thead')
  expect(thead).toBeTruthy()
  if (expected.stickyHeader) {
    expect(thead!.className).toContain('sticky')
    expect(thead!.className).toContain('top-0')
  }

  const colHeaders = Array.from(table.querySelectorAll('thead th'))
  expect(colHeaders).toHaveLength(expected.colHeaders.length)
  for (let i = 0; i < colHeaders.length; i++) {
    expect(colHeaders[i].getAttribute('scope')).toBe('col')
    expect(colHeaders[i].textContent?.trim()).toBe(expected.colHeaders[i])
  }

  const rows = Array.from(table.querySelectorAll('tbody tr'))
  expect(rows).toHaveLength(expected.expectedRowCount)
  for (const row of rows) {
    const rowHeaders = row.querySelectorAll(':scope > th[scope="row"]')
    expect(rowHeaders).toHaveLength(1)
    expect(rowHeaders[0].textContent?.trim().length).toBeGreaterThan(0)
  }
}

describe('DataTable primitive and migrated views — WCAG 2.2 SC 1.3.1 & axe-core verification', () => {
  beforeEach(() => {
    resetMocks()
    resetLibraryTabCachesForTests()
    document.body.innerHTML = ''
  })

  it('DataTable renders sr-only or visible caption, scope="col", scope="row", sticky header, alignment, and passes axe-core', async () => {
    interface SampleRow {
      id: string
      name: string
      count: number
    }
    const columns: DataTableColumn<SampleRow>[] = [
      { key: 'name', label: 'Name', align: 'left' },
      { key: 'count', label: 'Count', align: 'right' },
    ]
    const rows: SampleRow[] = [
      { id: '1', name: 'Alpha', count: 12 },
      { id: '2', name: 'Beta', count: 34 },
    ]

    const wrapper = mount(DataTable<SampleRow>, {
      props: {
        caption: 'Sample dataset',
        columns,
        rows,
        rowKey: (r) => r.id,
        stickyHeader: true,
      },
      attachTo: document.body,
    })

    const table = wrapper.element as HTMLTableElement
    assertTableSemantics(table, {
      captionPattern: /^Sample dataset$/,
      colHeaders: ['Name', 'Count'],
      expectedRowCount: 2,
      stickyHeader: true,
    })
    expect(table.querySelector('caption')!.classList.contains('sr-only')).toBe(true)
    expect(table.querySelectorAll('thead th')[1].classList.contains('text-right')).toBe(true)

    await expectNoTableA11yViolations(table)

    await wrapper.setProps({ captionVisible: true })
    expect(table.querySelector('caption')!.classList.contains('sr-only')).toBe(false)

    await expectNoTableA11yViolations(table)
    wrapper.unmount()
  })

  it('LibraryDuplicatesView renders accessible captions, column scopes, and row headers on both cluster tracks and field diff tables', async () => {
    const tracks = [
      {
        id: 11,
        title: 'Duplicate Song A',
        artistName: 'Artist One',
        albumName: 'Album One',
        durationMs: 200000,
        isrc: 'USABC1234567',
        acoustidFingerprint: null,
        audioQuality: 'lossless',
        downloadStatus: 'downloaded',
        downloadQuality: 'FLAC 24/96',
        sources: [],
        accounts: [],
      },
      {
        id: 12,
        title: 'Duplicate Song B',
        artistName: 'Artist One',
        albumName: 'Album One',
        durationMs: 201000,
        isrc: 'USABC1234567',
        acoustidFingerprint: null,
        audioQuality: 'high',
        downloadStatus: 'pending',
        downloadQuality: null,
        sources: [],
        accounts: [],
      },
    ]

    mockInvoke((cmd) => {
      if (cmd === 'get_track_duplicate_clusters') {
        return [{ clusterId: 42, reasons: ['isrc'], keys: [], tracks }]
      }
      if (cmd === 'get_track_merges') return []
      if (cmd === 'get_track_merge_proposals') return []
      if (cmd === 'get_track_duplicate_dismissals') return []
      if (cmd === 'get_track_duplicate_diff') {
        return [
          { field: 'title', label: 'Title', sourceValue: 'Duplicate Song A', targetValue: 'Duplicate Song B', differs: true },
          { field: 'isrc', label: 'ISRC', sourceValue: 'USABC1234567', targetValue: 'USABC1234567', differs: false },
        ]
      }
      return []
    })

    const wrapper = mount(LibraryDuplicatesView, {
      attachTo: document.body,
      global: { stubs: { RouterLink: true } },
    })
    await flushPromises()
    await nextTick()

    await wrapper.find('[data-testid="duplicate-compare"]').trigger('click')
    await flushPromises()
    await nextTick()

    const tables = Array.from(wrapper.element.querySelectorAll('table')) as HTMLTableElement[]
    expect(tables).toHaveLength(2)

    assertTableSemantics(tables[0], {
      captionPattern: /Duplicate tracks in cluster 42/i,
      colHeaders: ['Track', 'Quality', 'Sources', 'Accounts', 'Download'],
      expectedRowCount: 2,
    })

    assertTableSemantics(tables[1], {
      captionPattern: /Field differences for cluster 42/i,
      colHeaders: ['Field', 'Source', 'Target', 'Differs'],
      expectedRowCount: 2,
    })

    await expectNoTableA11yViolations(tables[0])
    await expectNoTableA11yViolations(tables[1])
    wrapper.unmount()
  })

  it('MigrationView renders accessible caption, 6 column scopes, and Date row headers on history table', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_service_statuses') return []
      if (cmd === 'get_accounts') return []
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return []
      if (cmd === 'get_migration_templates') return []
      if (cmd === 'get_migration_history') {
        return [
          {
            id: 'job-1',
            source_service: 'spotify',
            destination_service: 'qobuz',
            source_account_id: 1,
            destination_account_id: 2,
            source_playlist_ids: null,
            collections: null,
            options: '{}',
            status: 'completed',
            total_items: 10,
            completed_items: 10,
            failed_items: 0,
            skipped_items: 0,
            started_at: null,
            completed_at: null,
            error_message: null,
            created_at: '2026-01-01T00:00:00Z',
          },
        ]
      }
      return []
    })

    const wrapper = mount(MigrationView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    const table = wrapper.element.querySelector('table.history-table') as HTMLTableElement
    expect(table).toBeTruthy()
    assertTableSemantics(table, {
      captionPattern: /Migration history/i,
      colHeaders: ['Date', 'Migration', 'Content', 'Status', 'Success Rate', 'Actions'],
      expectedRowCount: 1,
    })

    await expectNoTableA11yViolations(table)
    wrapper.unmount()
  })

  it('AccountsView renders accessible caption, 5 column scopes, and Time row headers on activity log table', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_service_statuses') return []
      if (cmd === 'get_accounts') return []
      if (cmd === 'list_library_roots') return []
      return []
    })

    const wrapper = mount(AccountsView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    emitMockEvent(TauriEvents.SYNC_COMPLETE, { service: 'qobuz' })
    await flushPromises()
    await nextTick()

    const activityTab = wrapper.find('[data-testid="accounts-tab-activity"]')
    if (activityTab.exists()) {
      await activityTab.trigger('click')
      await nextTick()
    }

    const table = wrapper.element.querySelector('table') as HTMLTableElement
    expect(table).toBeTruthy()
    assertTableSemantics(table, {
      captionPattern: /Recent account activity/i,
      colHeaders: ['Time', 'Service', 'Action', 'Result', 'Status'],
      expectedRowCount: table.querySelectorAll('tbody tr').length,
    })
    expect(table.querySelectorAll('tbody tr').length).toBeGreaterThan(0)
    expect(table.querySelector('tbody tr th[scope="row"]')?.getAttribute('data-testid')).toBe('activity-time')

    await expectNoTableA11yViolations(table)
    wrapper.unmount()
  })

  it('MetadataView renders sticky comparison table with Field row headers preserving interactive button focus and adopt behavior', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_library') {
        return {
          tracks: [
            {
              id: 1,
              title: 'Database Title',
              artist_name: 'Test Artist',
              artist_id: null,
              album_name: 'Test Album',
              album_id: null,
              duration_ms: 180000,
              isrc: 'ISRC1000',
              services: 'Spotify',
              quality: '320kbps',
              download_status: 'downloaded',
              metadata_score: 80,
              lyrics_type: 'none',
              cover_art_url: null,
              track_number: 1,
              disc_number: 1,
              genre: 'Rock',
              bpm: 120,
              musical_key: 'C Major',
              release_year: 2020,
              explicit: false,
              file_path: '/music/test.flac',
              musicbrainz_id: 'mbid-1',
            },
          ],
          total: 1,
          offset: 0,
          limit: 500,
          has_more: false,
        }
      }
      if (cmd === 'get_metadata_stats') {
        return {
          total_tracks: 1,
          with_isrc: 1,
          with_musicbrainz_id: 1,
          with_album: 1,
          with_year: 1,
          with_genre: 1,
          with_art: 0,
          average_completeness: 80,
        }
      }
      if (cmd === 'get_metadata_preferences') {
        return {
          enable_musicbrainz: true,
          enable_lastfm: false,
          enable_acoustid: false,
          weight_album: 1,
          weight_isrc: 1,
          weight_mb_id: 1,
          weight_cover: 1,
          weight_year: 1,
          weight_genre: 1,
        }
      }
      if (cmd === 'read_track_tags') {
        return {
          file_path: '/music/test.flac',
          file_format: 'flac',
          cover_present: false,
          unsynced_lyrics_present: false,
          tags_match: false,
          all_tags: {
            TITLE: ['File Title'],
            ARTIST: ['Test Artist'],
            ALBUM: ['Test Album'],
            GENRE: ['Rock'],
            TRACKNUMBER: ['7'],
          },
        }
      }
      return null
    })

    const wrapper = mount(MetadataView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    await wrapper.find('.track-row').trigger('click')
    await flushPromises()
    await nextTick()

    const compareBtn = wrapper.findAll('button').find((b) => b.text().includes('Compare Sources'))
    expect(compareBtn).toBeTruthy()
    await compareBtn!.trigger('click')
    await flushPromises()
    await nextTick()

    const modalEl = document.body.querySelector('.comparison-modal')
    expect(modalEl).toBeTruthy()
    const modalBody = modalEl!.querySelector<HTMLElement>('.modal-body')
    expect(modalBody).toBeTruthy()
    expect(modalBody!.style.getPropertyValue('--scroll-clearance-top')).toBe('56px')

    const table = modalEl!.querySelector('table') as HTMLTableElement
    expect(table).toBeTruthy()

    assertTableSemantics(table, {
      captionPattern: /Database and file tag comparison/i,
      colHeaders: ['Field', 'Database (editable)', 'File Tags (FLAC)', 'Differs'],
      expectedRowCount: table.querySelectorAll('tbody tr').length,
      stickyHeader: true,
    })

    const titleBtn = table.querySelector<HTMLButtonElement>('tbody th[scope="row"] button[aria-label="Adopt file value for Title"]')
    expect(titleBtn).toBeTruthy()
    titleBtn!.focus()
    expect(document.activeElement).toBe(titleBtn)

    titleBtn!.click()
    await nextTick()
    expect(table.textContent).toContain('File Title')

    await expectNoTableA11yViolations(table)
    wrapper.unmount()
  })

  it('DataTable stickyHeader publishes --scroll-clearance-top to BaseModal .modal-body and plain overflow scroll containers and cleans up when disabled', async () => {
    const columns: DataTableColumn<{ id: string; name: string }>[] = [
      { key: 'name', label: 'Name' },
    ]
    const rows = [{ id: '1', name: 'Track A' }]

    const sticky = ref(true)
    const open = ref(true)

    const ModalHost = defineComponent({
      components: { BaseModal, DataTable },
      setup() {
        return { open, sticky, columns, rows }
      },
      template: `
        <BaseModal v-model:open="open" title="Sticky Table Modal">
          <DataTable
            caption="Test sticky modal table"
            :columns="columns"
            :rows="rows"
            :sticky-header="sticky"
          />
        </BaseModal>
      `,
    })

    const modalWrapper = mount(ModalHost, { attachTo: document.body })
    await nextTick()
    await nextTick()

    const modalBody = document.body.querySelector<HTMLElement>('.modal-body')
    expect(modalBody).toBeTruthy()
    expect(modalBody!.style.getPropertyValue('--scroll-clearance-top')).toBe('56px')

    sticky.value = false
    await nextTick()
    await nextTick()
    expect(modalBody!.style.getPropertyValue('--scroll-clearance-top')).toBe('')
    modalWrapper.unmount()

    const plainSticky = ref(true)
    const PlainHost = defineComponent({
      components: { DataTable },
      setup() {
        return { plainSticky, columns, rows }
      },
      template: `
        <div data-testid="plain-scroller" class="overflow-y-auto">
          <DataTable
            caption="Plain scroller table"
            :columns="columns"
            :rows="rows"
            :sticky-header="plainSticky"
          />
        </div>
      `,
    })

    const plainWrapper = mount(PlainHost, { attachTo: document.body })
    await nextTick()
    await nextTick()

    const plainScroller = plainWrapper.get('[data-testid="plain-scroller"]').element as HTMLElement
    expect(plainScroller.style.getPropertyValue('--scroll-clearance-top')).toBe('56px')

    plainSticky.value = false
    await nextTick()
    await nextTick()
    expect(plainScroller.style.getPropertyValue('--scroll-clearance-top')).toBe('')
    plainWrapper.unmount()
  })
})

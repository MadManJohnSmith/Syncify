import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import LibraryView from '@/views/LibraryView.vue'
import { mockInvoke, resetMocks } from '../setup'

const STORAGE_KEY = 'syncify_library_columns_order'

function sampleTrack() {
  return {
    id: 1,
    title: 'Sample Track',
    artist_name: 'Sample Artist',
    artist_id: null,
    album_name: 'Sample Album',
    album_id: null,
    duration_ms: 180000,
    isrc: 'USRC17607839',
    services: 'Spotify',
    quality: 'FLAC',
    download_status: 'downloaded',
    metadata_score: 95,
    lyrics_type: 'synced',
    cover_art_url: null,
    track_number: 1,
    disc_number: 1,
    genre: 'Electronic',
    bpm: 120,
    musical_key: 'Am',
    release_year: 2024,
    explicit: false,
    file_path: '/music/sample.flac',
    musicbrainz_id: null,
  }
}

describe('LibraryView — accessible column reordering', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    localStorage.clear()
    document.body.innerHTML = ''
    mockInvoke((cmd) => {
      if (cmd === 'query_library') {
        return { tracks: [sampleTrack()], total: 1, offset: 0, limit: 50, has_more: false }
      }
      return null
    })
  })

  it('reorders columns via Move left/right buttons, disables boundaries, persists to localStorage, keeps focus, and announces status', async () => {
    const wrapper = mount(LibraryView, { attachTo: document.body })
    await flushPromises()

    const initialOrder = wrapper.findAll('.column-header').map(el => el.attributes('data-col-id'))
    expect(initialOrder).toEqual(['index', 'title', 'time', 'services', 'meta', 'lyrics', 'dl', 'quality'])

    // First column (#) cannot move left; last column (Quality) cannot move right.
    expect(wrapper.get('button[aria-label="Move # column left"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('button[aria-label="Move # column right"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.get('button[aria-label="Move Quality column left"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.get('button[aria-label="Move Quality column right"]').attributes('disabled')).toBeDefined()

    // Click Move Quality column left.
    await wrapper.get('button[aria-label="Move Quality column left"]').trigger('click')
    await flushPromises()

    const updatedOrder = wrapper.findAll('.column-header').map(el => el.attributes('data-col-id'))
    expect(updatedOrder).toEqual(['index', 'title', 'time', 'services', 'meta', 'lyrics', 'quality', 'dl'])
    expect(JSON.parse(localStorage.getItem(STORAGE_KEY) || '[]')).toEqual(updatedOrder)

    // Focus stays on Move Quality column left button.
    expect(document.activeElement).toBe(
      wrapper.get('button[aria-label="Move Quality column left"]').element,
    )

    const status = wrapper.get('[data-testid="library-column-reorder-status"]')
    expect(status.attributes('role')).toBe('status')
    expect(status.text()).toBe('Moved Quality column to position 7 of 8')

    wrapper.unmount()
  })

  it('reorders columns with Alt+ArrowLeft and Alt+ArrowRight while preserving focus on the column header', async () => {
    const wrapper = mount(LibraryView, { attachTo: document.body })
    await flushPromises()

    const timeHeader = wrapper.get('.column-header[data-col-id="time"]')
    expect(timeHeader.attributes('aria-keyshortcuts')).toBe('Alt+ArrowLeft Alt+ArrowRight')
    ;(timeHeader.element as HTMLElement).focus()

    await timeHeader.trigger('keydown', { key: 'ArrowLeft', altKey: true })
    await flushPromises()

    const updatedOrder = wrapper.findAll('.column-header').map(el => el.attributes('data-col-id'))
    expect(updatedOrder).toEqual(['index', 'time', 'title', 'services', 'meta', 'lyrics', 'dl', 'quality'])
    expect(JSON.parse(localStorage.getItem(STORAGE_KEY) || '[]')).toEqual(updatedOrder)

    expect(document.activeElement).toBe(wrapper.get('.column-header[data-col-id="time"]').element)
    expect(wrapper.get('[data-testid="library-column-reorder-status"]').text()).toBe(
      'Moved Time column to position 2 of 8',
    )

    wrapper.unmount()
  })
})

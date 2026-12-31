/**
 * DownloadsViewQuality.spec.ts
 * 
 * Comprehensive tests for Quality Policy decision rendering, physical quality representation,
 * accessibility text, and provider/quality fallback transparency.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import DownloadsView from '@/views/DownloadsView.vue'
import { mockInvoke, resetMocks } from '../setup'

const mockQualityQueueItems = [
  // 1. Completed with Quality Fallback: Tidal returned AAC 320 kbps when Hi-Res Lossless was requested
  {
    id: 1,
    track_id: 101,
    target_title: 'Tidal AAC Fallback Track',
    target_artist: 'Artist One',
    target_album: 'Album One',
    service_name: 'tidal',
    service: 'tidal',
    quality_preference: 'HI_RES_LOSSLESS',
    requested_quality: 'HI_RES_LOSSLESS',
    effective_quality: '320kbps',
    requested_format: 'FLAC',
    effective_format: 'AAC',
    quality_decision: 'CompletedWithQualityFallback',
    provider_fallback_used: 0,
    quality_fallback_used: 1,
    decision_reason: 'Provider returned AAC; lossy fallback is enabled',
    status: 'complete',
    priority: 50,
    progress_percent: 100,
    error_message: null,
    created_at: '2026-08-20T10:00:00Z',
    started_at: '2026-08-20T10:01:00Z',
    completed_at: '2026-08-20T10:02:00Z',
  },
  // 2. Completed with Provider Fallback: Spotify requested -> Qobuz provided FLAC 16-bit / 44.1 kHz
  {
    id: 2,
    track_id: 102,
    target_title: 'Spotify to Qobuz Provider Fallback Track',
    target_artist: 'Artist Two',
    target_album: 'Album Two',
    service_name: 'spotify',
    original_service: 'spotify',
    effective_service: 'qobuz',
    quality_preference: 'LOSSLESS',
    requested_quality: 'LOSSLESS',
    effective_quality: 'FLAC 16-bit / 44.1 kHz',
    requested_format: 'FLAC',
    effective_format: 'FLAC',
    quality_decision: 'CompletedWithProviderFallback',
    provider_fallback_used: 1,
    quality_fallback_used: 0,
    status: 'complete',
    priority: 50,
    progress_percent: 100,
    error_message: null,
    created_at: '2026-08-20T10:00:00Z',
    started_at: '2026-08-20T10:01:00Z',
    completed_at: '2026-08-20T10:02:00Z',
  },
  // 3. Rejected Quality: Tidal returned AAC 320 kbps when Lossless was requested under strict policy -> No file saved
  {
    id: 3,
    track_id: 103,
    target_title: 'Strict Quality Rejection Track',
    target_artist: 'Artist Three',
    target_album: 'Album Three',
    service_name: 'tidal',
    service: 'tidal',
    quality_preference: 'LOSSLESS',
    requested_quality: 'LOSSLESS',
    effective_quality: '320',
    requested_format: 'FLAC',
    effective_format: 'AAC',
    quality_decision: 'RejectedQuality',
    provider_fallback_used: 0,
    quality_fallback_used: 0,
    decision_reason: 'Provider returned AAC; lossy fallback is disabled',
    status: 'failed',
    priority: 50,
    progress_percent: 0,
    error_message: 'Quality rejection: requested_lossless_but_received_aac',
    last_error: 'Quality rejection: requested_lossless_but_received_aac',
    created_at: '2026-08-20T10:00:00Z',
    started_at: '2026-08-20T10:01:00Z',
    completed_at: null,
  }
]

const mockStats = {
  total: 3,
  queued: 0,
  downloading: 0,
  completed: 2,
  failed: 1,
  paused: 0,
}

const mockWorkerStatus = {
  running: true,
  paused: false,
  active_downloads: 0,
  max_concurrent: 3,
  is_running: true,
  is_paused: false,
}

describe('DownloadsView Quality Decision & Policy Transparency', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('renders completed item with quality fallback decision details', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQualityQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
      if (command === 'audit_download_queue') return {
        total_items: 3,
        ready_count: 0,
        source_locked_count: 3,
        legacy_unresolved_count: 0,
        stale_source_count: 0,
        ambiguous_source_count: 0,
        source_identity_missing_count: 0,
        completed_count: 2,
        failed_count: 1,
        downloading_count: 0,
      }
      return []
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // Expand details for track 1 (id: 1)
    const infoButtons = wrapper.findAll('.completed-item button[title*="Phase Timings"]')
    expect(infoButtons.length).toBeGreaterThan(0)
    await infoButtons[0].trigger('click')
    await flushPromises()

    const text = wrapper.text()
    // 1. Requested quality
    expect(text).toContain('Requested:')
    expect(text).toContain('Hi-Res Lossless')

    // 2. Provider
    expect(text).toContain('Provider:')
    expect(text).toContain('Tidal')

    // 3. Received quality
    expect(text).toContain('Received:')
    expect(text).toContain('AAC 320 kbps')

    // 4. Result: Completed with quality fallback
    expect(text).toContain('Completed with quality fallback')

    // 5. Reason
    expect(text).toContain('Reason:')
    expect(text).toContain('Provider returned AAC; lossy fallback is enabled')

    // 6. #493: the row badge shows what was delivered, never the request
    const cells = wrapper.find('.completed-item').findAll(':scope > span').map((cell) => cell.text())
    expect(cells[4]).toBe('Hi-Res Lossless') // pedida
    expect(cells[5]).toMatch(/AAC 320 kbps/) // entregada
    expect(cells[5]).toMatch(/below requested quality/)

    // 7. Accessible aria-label present
    const decisionBox = wrapper.find('.quality-decision-box')
    expect(decisionBox.exists()).toBe(true)
    expect(decisionBox.attributes('aria-label')).toContain('Quality decision for Tidal AAC Fallback Track')
  })
})

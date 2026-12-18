/**
 * RepairHistoryModal.spec.ts
 * Comprehensive unit tests for S163: Applied Repairs History Modal UI (Append-Only Audit Trail)
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import RepairHistoryModal from '@/components/RepairHistoryModal.vue';
import type { RepairHistoryRecord } from '@/api/types';
import { mockInvoke, resetMocks } from '../setup';

describe('RepairHistoryModal', () => {
  beforeEach(() => {
    resetMocks();
    vi.clearAllMocks();
  });

  const sampleRecordSuccess: RepairHistoryRecord = {
    id: 1,
    repair_id: 'rep_dl_918_1724123456000',
    timestamp: '2026-08-20 03:00:00',
    download_id: 918,
    old_track_id: 19495,
    new_track_id: 50,
    old_path: '/Music/Syncify/Unknown Artist/Unknown Album/01 - Tidal Track 134683067.flac',
    new_path: '/Music/Syncify/Radiohead/1997 - OK Computer/01 - Airbag.flac',
    input_file_hash: 'a8f9c2d1e0b3456789abcdef0123456789abcdef0123456789abcdef01234567',
    output_file_hash: 'b7e8d1c0f9a234567890abcdef01234567890abcdef01234567890abcdef0123',
    audio_payload_hash_before: 'flac_frames:11223344556677889900aabbccddeeff',
    audio_payload_hash_after: 'flac_frames:11223344556677889900aabbccddeeff',
    baseline_validation: 'valid',
    actions: [
      'validated_baseline',
      'tags_applied',
      'audio_payload_invariance_verified',
      'moved_audio',
      'database_updated',
      'ghost_cleanup: track_id 19495'
    ],
    rollback_state: null,
    provenance: 'tidal_pipeline.re_enrich',
    result: 'success',
    details_json: null,
  };

  const sampleRecordFailed: RepairHistoryRecord = {
    id: 2,
    repair_id: 'rep_dl_919_1724123499000',
    timestamp: '2026-08-20 03:05:00',
    download_id: 919,
    old_track_id: 19496,
    new_track_id: 43,
    old_path: '/Music/Syncify/Unknown Artist/Unknown Album/02 - Tidal Track 280721704.flac',
    new_path: '/Music/Syncify/David Bowie/2016 - Blackstar/01 - Blackstar.flac',
    input_file_hash: '3f7b2c1d9e8a76543210fedcba9876543210fedcba9876543210fedcba987654',
    output_file_hash: null,
    audio_payload_hash_before: 'flac_frames:99887766554433221100ffeeddccbbaa',
    audio_payload_hash_after: null,
    baseline_validation: 'repair_input_changed',
    actions: ['validated_baseline'],
    rollback_state: 'AbortedWithoutMutation: Baseline validation failed',
    provenance: 'tidal_pipeline.re_enrich',
    result: 'failed',
    details_json: null,
  };

  it('renders error state on command failure and allows retry', async () => {
    let callCount = 0;
    mockInvoke((cmd) => {
      if (cmd === 'get_repair_history') {
        callCount++;
        if (callCount === 1) {
          throw new Error('Database locked');
        }
        return [sampleRecordSuccess];
      }
      return null;
    });

    const wrapper = mount(RepairHistoryModal, { global: { stubs: { teleport: true } },
      props: {
        modelValue: true,
      },
    });

    await flushPromises();

    expect(wrapper.text()).toContain('Failed to load repair history');
    expect(wrapper.text()).toContain('Database locked');

    // Click retry
    const retryBtn = wrapper.find('[data-testid="repair-history-retry"]');
    expect(retryBtn.exists()).toBe(true);
    await retryBtn.trigger('click');
    await flushPromises();

    expect(wrapper.text()).toContain('rep_dl_918_1724123456000');
    expect(wrapper.text().toLowerCase()).toContain('success');
  });

  it('filters records by search query and result dropdown', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_repair_history') {
        return [sampleRecordSuccess, sampleRecordFailed];
      }
      return null;
    });

    const wrapper = mount(RepairHistoryModal, { global: { stubs: { teleport: true } },
      props: {
        modelValue: true,
      },
    });

    await flushPromises();

    // Las filas visibles se identifican por su repair_id, no por texto suelto
    // del contenedor entero.
    const visibleRepairIds = () =>
      wrapper.findAll('.repair-history-card').map(card => card.text().match(/rep_dl_\d+_\d+/)?.[0]);

    // Filter by Result: success
    const select = wrapper.find('select');
    await select.setValue('success');
    expect(visibleRepairIds()).toEqual(['rep_dl_918_1724123456000']);

    // Filter by Result: failed
    await select.setValue('failed');
    expect(visibleRepairIds()).toEqual(['rep_dl_919_1724123499000']);

    // Reset filter and search by query
    await select.setValue('all');
    const searchInput = wrapper.find('input[type="text"]');
    await searchInput.setValue('Airbag');
    expect(visibleRepairIds()).toEqual(['rep_dl_918_1724123456000']);
  });
});

/**
 * TidalRepairReviewModal.spec.ts
 * Comprehensive test suite for S158: Tidal Metadata & Path Repair Review UI (Dry-Run Only)
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import TidalRepairReviewModal from '@/components/TidalRepairReviewModal.vue';
import type { DownloadRepairDryRunItem } from '@/api/types';
import { mockInvoke, resetMocks } from '../setup';

describe('TidalRepairReviewModal', () => {
  beforeEach(() => {
    resetMocks();
    vi.clearAllMocks();
  });

  const sampleRepairItem1: DownloadRepairDryRunItem = {
    download_id: 918,
    old_track_id: 19495,
    new_track_id: 50,
    old_path: '/Music/Unknown Artist/2024 - Unknown Album/01 - Tidal Track 134683067.flac',
    new_path: '/Music/UPSAHL/2020 - 12345SEX/01 - 12345SEX.flac',
    old_title: 'Tidal Track 134683067',
    new_title: '12345SEX',
    old_artist: 'Unknown Artist',
    new_artist: 'UPSAHL',
    old_album: 'Unknown Album',
    new_album: '12345SEX',
    old_hash: 'a8f9c2d1e0b3456789abcdef0123456789abcdef0123456789abcdef01234567',
    expected_hash_after: null,
    flac_operation: 'Retag Vorbis comments and atomic move',
    lrc_operation: 'Fetch synchronized LRC and save sidecar',
    cover_operation: 'Download high-res artwork to cover.jpg',
    downloads_update: 'Update track_id 19495 -> 50, file_path, metadata_completeness -> 100',
    ghost_cleanup: 'Purge ghost track 19495 and ghost album 14156',
    rollback_plan: 'Transactional SQLite rollback on tag failure',
    planned_action: 'Enrich and move to canonical library path',
    confidence: 1.0,
    provenance: 'sqlite.track_sources + tracks',
    no_redownload_confirmed: true,
  };

  const sampleRepairItem2_symbolic: DownloadRepairDryRunItem = {
    download_id: 919,
    old_track_id: 19496,
    new_track_id: 43,
    old_path: '/Music/Unknown Artist/2024 - Unknown Album/01 - Tidal Track 280721704.flac',
    new_path: '/Music/David Bowie/2016 - Blackstar/01 - Blackstar [Tidal-280721704].flac',
    old_title: 'Tidal Track 280721704',
    new_title: '\u2605 (Blackstar)',
    old_artist: 'Unknown Artist',
    new_artist: 'David Bowie',
    old_album: 'Unknown Album',
    new_album: 'Blackstar',
    old_hash: '3f7b2c1d9e8a76543210fedcba9876543210fedcba9876543210fedcba987654',
    expected_hash_after: null,
    flac_operation: 'Retag Vorbis comments and atomic move',
    lrc_operation: 'Fetch synchronized LRC and save sidecar',
    cover_operation: 'Verify existing cover.jpg',
    downloads_update: 'Update track_id 19496 -> 43, file_path, metadata_completeness -> 100',
    ghost_cleanup: 'Purge ghost track 19496 and ghost album 14157',
    rollback_plan: 'Transactional SQLite rollback on tag failure',
    planned_action: 'Enrich and move with disambiguated filename',
    confidence: 1.0,
    provenance: 'sqlite.track_sources + tracks',
    no_redownload_confirmed: true,
  };

  it('renders symbolic title path without garbling and with deterministic clean filename', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_tidal_repair_dry_run') {
        return [sampleRepairItem2_symbolic];
      }
      return null;
    });

    const wrapper = mount(TidalRepairReviewModal, { global: { stubs: { teleport: true } },
      props: {
        modelValue: true,
      },
    });
    await flushPromises();

    // Symbolic star title in target metadata
    expect(wrapper.text()).toContain('\u2605 (Blackstar)');
    expect(wrapper.text()).toContain('David Bowie');
    expect(wrapper.text()).toContain('Blackstar');

    // Clean ASCII deterministic new path
    expect(wrapper.text()).toContain('/Music/David Bowie/2016 - Blackstar/01 - Blackstar [Tidal-280721704].flac');
  });

  it('exports and copies clean plan containing zero secrets', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_tidal_repair_dry_run') {
        return [sampleRepairItem1, sampleRepairItem2_symbolic];
      }
      return null;
    });

    let clipboardText = '';
    Object.assign(navigator, {
      clipboard: {
        writeText: vi.fn(async (text: string) => {
          clipboardText = text;
        }),
      },
    });

    const wrapper = mount(TidalRepairReviewModal, { global: { stubs: { teleport: true } },
      props: {
        modelValue: true,
      },
    });
    await flushPromises();

    const copyBtn = wrapper.findAll('button').find((b) => b.text().includes('Copy repair plan'));
    expect(copyBtn).toBeDefined();
    await copyBtn!.trigger('click');
    await flushPromises();

    expect(navigator.clipboard.writeText).toHaveBeenCalled();
    expect(clipboardText.length).toBeGreaterThan(0);

    // Parse copied plan
    const parsed = JSON.parse(clipboardText);
    expect(Array.isArray(parsed)).toBe(true);
    expect(parsed.length).toBe(2);

    // Verify ZERO secret tokens/passwords/keys in exported JSON
    const secretRegex = /(token|secret|bearer|authorization|password|api_key|credential)/i;
    expect(secretRegex.test(clipboardText)).toBe(false);
  });
});

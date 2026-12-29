/**
 * TidalRepairReviewModal.spec.ts
 * Comprehensive test suite for Tidal Metadata & Path Repair Review & Apply UI
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import TidalRepairReviewModal from '@/components/TidalRepairReviewModal.vue';
import type { DownloadRepairDryRunItem } from '@/api/types';
import { mockInvoke, resetMocks } from '../setup';

const mockConfirm = vi.fn<(...args: unknown[]) => Promise<boolean>>(async () => true);
const mockToastSuccess = vi.fn();
const mockToastWarning = vi.fn();
const mockToastError = vi.fn();

vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>();
  return {
    ...actual,
    confirm: (...args: unknown[]) => mockConfirm(...args),
    useToast: () => ({
      success: mockToastSuccess,
      warning: mockToastWarning,
      error: mockToastError,
      info: vi.fn(),
    }),
  };
});

describe('TidalRepairReviewModal', () => {
  beforeEach(() => {
    resetMocks();
    vi.clearAllMocks();
    mockConfirm.mockResolvedValue(true);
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
    baseline: {
      file_path: '/Music/Unknown Artist/2024 - Unknown Album/01 - Tidal Track 134683067.flac',
      input_sha256: 'a8f9c2d1e0b3456789abcdef0123456789abcdef0123456789abcdef01234567',
      input_size: 1024,
      input_modified_at: 1700000000,
    },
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
    baseline: {
      file_path: '/Music/Unknown Artist/2024 - Unknown Album/01 - Tidal Track 280721704.flac',
      input_sha256: '3f7b2c1d9e8a76543210fedcba9876543210fedcba9876543210fedcba987654',
      input_size: 2048,
      input_modified_at: 1700000001,
    },
  };

  it('renders symbolic title path without garbling and hides technical details by default', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_tidal_repair_dry_run') {
        return [sampleRepairItem2_symbolic];
      }
      return null;
    });

    const wrapper = mount(TidalRepairReviewModal, {
      global: { stubs: { teleport: true } },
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

    // Raw hashes, IDs, provenance, and SQLite jargon are hidden until expanded
    expect(wrapper.text()).not.toContain('Download ID: #919');
    expect(wrapper.text()).not.toContain('3f7b2c1d9e8a7654');
    expect(wrapper.text()).not.toContain('Atomic SQLite Cleanup');
    expect(wrapper.text()).not.toContain('sqlite.track_sources + tracks');

    // Expanding Technical details reveals raw internals
    const toggle = wrapper.get('[data-testid="tidal-repair-details-toggle"]');
    expect(toggle.attributes('aria-expanded')).toBe('false');
    await toggle.trigger('click');
    expect(toggle.attributes('aria-expanded')).toBe('true');

    const details = wrapper.get('[data-testid="tidal-repair-details"]');
    expect(details.text()).toContain('Download ID: #919');
    expect(details.text()).toContain('Track ID: #19496');
    expect(details.text()).toContain('3f7b2c1d9e8a76543210fedcba9876543210fedcba9876543210fedcba987654');
    expect(details.text()).toContain('Atomic SQLite Cleanup');
  });

  it('exports and copies clean plan containing zero secrets and shows toast feedback', async () => {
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

    const wrapper = mount(TidalRepairReviewModal, {
      global: { stubs: { teleport: true } },
      props: {
        modelValue: true,
      },
    });
    await flushPromises();

    const copyBtn = wrapper.findAll('button').find((b) => b.text().includes('Copy repair plan'));
    expect(copyBtn).toBeDefined();
    expect(copyBtn!.classes()).toContain('btn--secondary');
    await copyBtn!.trigger('click');
    await flushPromises();

    expect(navigator.clipboard.writeText).toHaveBeenCalled();
    expect(mockToastSuccess).toHaveBeenCalledWith('Repair plan copied to clipboard');
    expect(clipboardText.length).toBeGreaterThan(0);

    // Parse copied plan
    const parsed = JSON.parse(clipboardText);
    expect(Array.isArray(parsed)).toBe(true);
    expect(parsed.length).toBe(2);

    // Verify ZERO secret tokens/passwords/keys in exported JSON
    const secretRegex = /(token|secret|bearer|authorization|password|api_key|credential)/i;
    expect(secretRegex.test(clipboardText)).toBe(false);
  });

  it('shows error toast when clipboard copy or JSON export fails', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_tidal_repair_dry_run') {
        return [sampleRepairItem1];
      }
      return null;
    });

    Object.assign(navigator, {
      clipboard: {
        writeText: vi.fn(async () => {
          throw new Error('Clipboard denied');
        }),
      },
    });

    const originalCreateObjectURL = URL.createObjectURL;
    URL.createObjectURL = vi.fn(() => {
      throw new Error('Blob failed');
    });

    try {
      const wrapper = mount(TidalRepairReviewModal, {
        global: { stubs: { teleport: true } },
        props: { modelValue: true },
      });
      await flushPromises();

      await wrapper.get('[data-testid="tidal-repair-copy"]').trigger('click');
      await flushPromises();
      expect(mockToastError).toHaveBeenCalledWith('Failed to copy repair plan', expect.stringContaining('Clipboard'));

      await wrapper.get('[data-testid="tidal-repair-export"]').trigger('click');
      await flushPromises();
      expect(mockToastError).toHaveBeenCalledWith('Failed to export repair plan', expect.stringContaining('Blob failed'));
    } finally {
      URL.createObjectURL = originalCreateObjectURL;
    }
  });

  it('prompts confirmation, applies repairs via apply_tidal_repair_plan, shows summary toast, and refreshes list', async () => {
    let dryRunCalls = 0;
    const applyCalls: Array<Record<string, unknown> | undefined> = [];

    mockInvoke((cmd, args) => {
      if (cmd === 'get_tidal_repair_dry_run') {
        dryRunCalls += 1;
        return dryRunCalls === 1 ? [sampleRepairItem1] : [];
      }
      if (cmd === 'apply_tidal_repair_plan') {
        applyCalls.push(args);
        return {
          total: 1,
          applied: 1,
          failed: 0,
          results: [
            {
              download_id: 918,
              title: '12345SEX',
              success: true,
              old_path: sampleRepairItem1.old_path,
              new_path: sampleRepairItem1.new_path,
              moved: true,
              tags_applied: true,
              error: null,
            },
          ],
          errors: [],
        };
      }
      return null;
    });

    const wrapper = mount(TidalRepairReviewModal, {
      global: { stubs: { teleport: true } },
      props: { modelValue: true },
    });
    await flushPromises();

    // First cancel confirmation — should NOT invoke apply
    mockConfirm.mockResolvedValueOnce(false);
    await wrapper.get('[data-testid="tidal-repair-apply"]').trigger('click');
    await flushPromises();
    expect(applyCalls).toHaveLength(0);

    // Now confirm — should invoke apply_tidal_repair_plan with confirmed: true and refresh dry-run
    mockConfirm.mockResolvedValueOnce(true);
    await wrapper.get('[data-testid="tidal-repair-apply"]').trigger('click');
    await flushPromises();

    expect(applyCalls).toHaveLength(1);
    expect(applyCalls[0]?.confirmed).toBe(true);
    expect(Array.isArray(applyCalls[0]?.plan)).toBe(true);
    expect(mockToastSuccess).toHaveBeenCalledWith(
      'Repaired 1 track',
      'Results have been recorded in Repair History.',
    );
    expect(dryRunCalls).toBe(2);
    expect(wrapper.text()).toContain('No Repairs Needed');
  });
});

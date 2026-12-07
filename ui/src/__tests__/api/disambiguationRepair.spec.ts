import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    executeDisambiguationRepair,
    normalizeDisambiguationRepairReport,
} from '../../api/metadata';
import type { DisambiguationRepairReport } from '../../api/types';

// Mock the Tauri invokeCommand bridge
vi.mock('../../api/tauri', () => ({
    invokeCommand: vi.fn(),
}));

import { invokeCommand } from '../../api/tauri';

const normalizedPlan: DisambiguationRepairReport = {
    dry_run: true,
    items: [
        {
            track_id: 2507,
            isrc: 'USSM12345678',
            current_audio_path: '/music/Album/19-2000.flac',
            target_audio_path: '/music/Album/19-2000 (Remastered).flac',
            current_lrc_path: '/music/Album/19-2000.lrc',
            target_lrc_path: '/music/Album/19-2000 (Remastered).lrc',
            source_title: '19-2000 (Soulchild Remix)',
            display_title: '19-2000',
            file_disambiguator: 'Remastered',
            sha256_before: 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
            status: 'ready',
            baseline: {
                file_path: '/music/Album/19-2000.flac',
                input_sha256: 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
                input_size: 4096,
                input_modified_at: 1755000000,
                audio_content_hash: '9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08',
                lrc_path: '/music/Album/19-2000.lrc',
                lrc_sha256: '2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae',
                lrc_size: 128,
                lrc_modified_at: 1755000001,
            },
            output_hashes: null,
            applied_actions: [],
            rollback_state: null,
        },
    ],
    total_candidates: 1,
    total_renamed: 0,
    total_skipped: 0,
    errors: [],
    applied_actions: [],
    rollback_state: null,
};

describe('Disambiguation Repair API (S143B/S159)', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    describe('planDisambiguationRepair Contract & Normalization', () => {
        it('normalizes a legacy camelCase payload without dropping fields', () => {
            const camelCasePayload = {
                dryRun: true,
                items: [
                    {
                        trackId: 2507,
                        currentAudioPath: '/music/Album/19-2000.flac',
                        targetAudioPath: '/music/Album/19-2000 (Remastered).flac',
                        status: 'ready',
                        appliedActions: [],
                        rollbackState: null,
                    },
                ],
                totalCandidates: 1,
                totalRenamed: 0,
                totalSkipped: 0,
                errors: [],
            };

            const result = normalizeDisambiguationRepairReport(camelCasePayload);

            expect(result.dry_run).toBe(true);
            expect(result.total_candidates).toBe(1);
            expect(result.items[0].track_id).toBe(2507);
            expect(result.items[0].current_audio_path).toBe('/music/Album/19-2000.flac');
            expect(result.items[0].target_audio_path).toBe('/music/Album/19-2000 (Remastered).flac');
        });
    });

    describe('executeDisambiguationRepair Confirmation Guard', () => {
        it('strictly rejects execution when confirmed is false without calling IPC', async () => {
            await expect(executeDisambiguationRepair(normalizedPlan, false)).rejects.toThrow(
                /execution requires explicit confirmation/i
            );
            expect(invokeCommand).not.toHaveBeenCalled();
        });
    });
});

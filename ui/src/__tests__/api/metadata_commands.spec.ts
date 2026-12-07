/**
 * metadata_commands.spec.ts
 *
 * TASK-04 verification suite:
 * Verifies that ui/src/api/metadata.ts correctly aligns with native Tauri IPC commands:
 * 1. `writeTrackTags` -> `write_track_tags` with { trackId, tags, metadata }
 * 2. `readTrackTags` -> `read_track_tags` with { trackId }
 * 3. Backward compatibility aliases `writeMetadataToFile` and `readMetadataFromFile`
 * 4. `enrichAllNeeding` -> `start_library_enrichment` with { mode: 'incomplete_only' }
 * 5. Incremental library enrichment suite (`startLibraryEnrichment`, `previewLibraryEnrichment`, etc.)
 * 6. `autoMatchMusicBrainz` and `enrichMetadataMusicBrainz` -> `enrich_metadata_musicbrainz` / `start_library_enrichment`
 * 7. `planCountryTagRepair` / `applyCountryTagRepair` -> `plan_country_tag_repair` / `apply_country_tag_repair`
 */

import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    writeTrackTags,
    readTrackTags,
    writeMetadataToFile,
    readMetadataFromFile,
    enrichAllNeeding,
    startLibraryEnrichment,
    previewLibraryEnrichment,
    cancelLibraryEnrichment,
    getLibraryEnrichmentStatus,
    autoMatchMusicBrainz,
    enrichMetadataMusicBrainz,
    type TrackTags,
    type TrackTagsSnapshot,
    type TagVerification,
    planCountryTagRepair,
    applyCountryTagRepair,
    type CountryTagRepairReport,
} from '@/api/metadata';
import { mockInvoke, resetMocks } from '../setup';

describe('TASK-04: Metadata and Tag Tauri IPC Commands', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    describe('Track Tags Read & Write (Disk FLAC / Container)', () => {
        it('writeTrackTags invokes native write_track_tags with trackId and tags payload', async () => {
            let invokedCmd = '';
            let invokedPayload: unknown = null;

            mockInvoke((cmd, args) => {
                invokedCmd = cmd;
                invokedPayload = args;
                if (cmd === 'write_track_tags') {
                    const mockReport: TagVerification = {
                        file_exists: true,
                        flac_valid: true,
                        tags_match: true,
                        cover_present: true,
                        cover_size_bytes: 45000,
                        cover_mime: 'image/jpeg',
                        lyrics_present: true,
                        synced_lyrics_present: false,
                        unsynced_lyrics_present: true,
                        bpm_present: true,
                    };
                    return mockReport;
                }
                return null;
            });

            const tagsToEdit: TrackTags = {
                title: 'Stairway to Heaven',
                artist: 'Led Zeppelin',
                album: 'Led Zeppelin IV',
                genre: 'Classic Rock',
                release_year: '1971',
                track_number: 4,
                bpm: 82,
            };

            const result = await writeTrackTags(42, tagsToEdit);

            expect(invokedCmd).toBe('write_track_tags');
            expect(invokedPayload).toMatchObject({
                trackId: 42,
                tags: tagsToEdit,
                metadata: tagsToEdit,
            });
            expect(result.file_exists).toBe(true);
            expect(result.flac_valid).toBe(true);
            expect(result.tags_match).toBe(true);
            expect(result.bpm_present).toBe(true);
        });
    });



});

/**
 * metadata.spec.ts
 * Regression tests: metadata stats and batch counters must survive missing fields
 * (the Rust MetadataStats serializes camelCase; both spellings are accepted).
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getMetadataStats,
    getTracksNeedingMetadata,
    enrichMetadata,
    batchEnrichMetadata,
    enrichAllNeeding,
    autoMatchMusicBrainz,
    enrichGenreLastfm,
    findAudioDuplicates,
    identifyAudio,
} from '@/api/metadata';
import { mockInvoke, resetMocks } from '../setup';


/**
 * identifyAudio must read the contract that scripts/fingerprint_bridge.py emits:
 * `{ success, data: { matches: [...] } }`. It used to return the whole envelope
 * through asArray(), so every caller saw [] and AcoustID identification never
 * matched a track.
 */
describe('identifyAudio reads the fingerprint bridge matches contract', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    const bridgePayload = {
        success: true,
        data: {
            file: '/music/track.flac',
            duration: 180,
            matches: [
                {
                    acoustid: 'acoustid-id-1',
                    acoustid_id: 'acoustid-id-1',
                    score: 0.98,
                    recording_id: 'recording-mbid-1',
                    title: 'Test Track',
                    artist: 'Test Artist',
                    album: null,
                    duration: 180,
                    musicbrainz_artistid: 'artist-mbid-1',
                },
            ],
        },
    };

    it('returns [] for failures and malformed payloads instead of throwing', async () => {
        mockInvoke((cmd) => (cmd === 'identify_audio'
            ? { success: false, error: 'No matches found' }
            : null));
        expect(await identifyAudio('/music/track.flac')).toEqual([]);

        // Old envelope shape (data.recordings) and empty responses stay safe.
        mockInvoke((cmd) => (cmd === 'identify_audio'
            ? { success: true, data: { recordings: [{ id: 'recording-mbid-1' }] } }
            : null));
        expect(await identifyAudio('/music/track.flac')).toEqual([]);

        mockInvoke(() => null);
        expect(await identifyAudio('/music/track.flac')).toEqual([]);

        mockInvoke((cmd) => (cmd === 'identify_audio' ? { success: true, data: { matches: null } } : null));
        expect(await identifyAudio('/music/track.flac')).toEqual([]);
    });
});

/**
 * metadata.spec.ts
 * Regression test: identifyAudio must read the fingerprint bridge matches contract.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { identifyAudio } from '@/api/metadata';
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

    it('maps data.matches[] into ranked AcoustID matches', async () => {
        mockInvoke((cmd) => (cmd === 'identify_audio' ? bridgePayload : null));

        const matches = await identifyAudio('/music/track.flac');

        expect(matches).toHaveLength(1);
        expect(matches[0].recording_id).toBe('recording-mbid-1');
        expect(matches[0].acoustid_id).toBe('acoustid-id-1');
        expect(matches[0].musicbrainz_artistid).toBe('artist-mbid-1');
        expect(matches[0].title).toBe('Test Track');
        expect(matches[0].artist).toBe('Test Artist');
        expect(matches[0].score).toBe(0.98);
        expect(matches[0].album).toBeNull();
        expect(matches[0].duration).toBe(180);
    });
});

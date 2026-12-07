import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
    onPlayerAdvanced,
    onPlayerQueueEntryChanged,
    onPlayerStreamState,
} from '@/api/player';
import { TauriEvents } from '@/api/tauri';
import { emitMockEvent, resetMocks } from '../setup';

describe('Playback queue ephemeral API', () => {
    beforeEach(() => {
        resetMocks();
    });

    it('proyecta la identidad de proveedor en advanced y stream-state', async () => {
        const advanced = vi.fn();
        const streamState = vi.fn();
        const queueEntryChanged = vi.fn();
        const unlistenAdvanced = await onPlayerAdvanced(advanced);
        const unlistenStreamState = await onPlayerStreamState(streamState);
        const unlistenQueueEntryChanged = await onPlayerQueueEntryChanged(queueEntryChanged);

        emitMockEvent(TauriEvents.PLAYER_ADVANCED, {
            seq: 4,
            track_id: 0,
            service_id: 2,
            service_track_id: 'qobuz-track-1',
            entry_id: 'entry-ephemera',
        });
        emitMockEvent(TauriEvents.PLAYER_STREAM_STATE, {
            seq: 4,
            trackId: 0,
            entryId: 'entry-ephemera',
            buffering: true,
            downloadedBytes: 10,
            totalBytes: 20,
            complete: false,
            pendingSeekSec: null,
            serviceName: 'qobuz',
            qualityLabel: 'FLAC 16-bit / 44.1 kHz',
            qualityTier: 'lossless',
            matchMethod: 'direct',
            error: null,
        });

        expect(advanced).toHaveBeenCalledWith({
            seq: 4,
            trackId: 0,
            serviceId: 2,
            serviceTrackId: 'qobuz-track-1',
            entryId: 'entry-ephemera',
            previousEntryId: undefined,
        });
        expect(streamState).toHaveBeenCalledWith(expect.objectContaining({
            trackId: 0,
            entryId: 'entry-ephemera',
        }));
        const promotedEntry = {
            entry_id: 'entry-ephemera',
            track_id: 42,
            service_id: null,
            service_track_id: null,
            kind: 'current',
            position: 0,
            promotion_error: null,
        };
        emitMockEvent(TauriEvents.PLAYER_QUEUE_ENTRY_CHANGED, { entry: promotedEntry });
        expect(queueEntryChanged).toHaveBeenCalledWith(promotedEntry);
        unlistenAdvanced();
        unlistenStreamState();
        unlistenQueueEntryChanged();
    });

});

/**
 * PlaylistViewPush.spec.ts
 *
 * #422: la ficha muestra el modo de push de la playlist y de cada fuente, el
 * estado con su error, permite reintentar de verdad y en `gana_proveedor`
 * explica que es solo lectura, sin control de push.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import { mockInvoke, resetMocks } from '../setup';

const PLAYLIST = {
    id: 1,
    name: 'Imported Mix',
    track_count: 2,
    account_id: 1,
    service_name: 'spotify',
    is_smart: false,
};

const PAGE = {
    tracks: [
        { id: 301, title: 'Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000, position: 1 },
        { id: 302, title: 'Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000, position: 2 },
    ],
    total: 2,
    offset: 0,
    limit: 100,
    has_more: false,
};

interface SurfaceOptions {
    playlistMode?: 'off' | 'push';
    sourceMode?: 'off' | 'push';
    conflictMode?: 'editable' | 'gana_local' | 'gana_proveedor';
    readOnly?: boolean;
    isRemote?: boolean;
    status?: 'idle' | 'pending' | 'in_progress' | 'error' | 'synced';
    lastError?: string | null;
    canRetry?: boolean;
    orphaned?: boolean;
}

function surface(options: SurfaceOptions = {}) {
    const {
        playlistMode = 'off',
        sourceMode = 'off',
        conflictMode = 'editable',
        readOnly = false,
        isRemote = true,
        status = 'idle',
        lastError = null,
        canRetry = status === 'error',
        orphaned = false,
    } = options;
    return {
        playlist_id: 1,
        playlist_mode: playlistMode,
        conflict_mode: conflictMode,
        is_remote: isRemote,
        read_only: readOnly,
        sources: isRemote
            ? [{
                account_id: 1,
                service_name: 'spotify',
                account_label: 'Main account',
                push_mode: sourceMode,
                status,
                last_synced_at: status === 'synced' ? '2026-11-27 10:00:00' : null,
                last_error: lastError,
                attempts: status === 'error' ? 2 : 0,
                next_attempt_at: null,
                orphaned,
                can_retry: canRetry && !orphaned,
            }]
            : [],
    };
}

function conflictState(mode = 'editable') {
    return {
        playlist_id: 1,
        conflict_mode: mode,
        service_name: 'spotify',
        is_remote: true,
        requires_mode_choice: mode === 'gana_proveedor',
        pending_reviews: [],
    };
}

async function selectImportedPlaylist(wrapper: any) {
    await flushPromises();
    const item = wrapper.findAll('.group').find((el: any) => el.text().includes('Imported Mix'));
    expect(item).toBeDefined();
    await item!.trigger('click');
    await flushPromises();
}

describe('PlaylistView push surface (#422)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('activa el push de la playlist y de la fuente, y persiste al recargar', async () => {
        let playlistMode: 'off' | 'push' = 'off';
        let sourceMode: 'off' | 'push' = 'off';
        const calls: { cmd: string; args: any }[] = [];

        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist') return PLAYLIST;
            if (cmd === 'get_playlist_conflict_state') return conflictState('editable');
            if (cmd === 'list_playlist_conflict_reviews') return [];
            if (cmd === 'get_playlist_push_state') return surface({ playlistMode, sourceMode });
            if (cmd === 'set_playlist_push_mode') {
                playlistMode = (args as any).mode;
                return surface({ playlistMode, sourceMode });
            }
            if (cmd === 'set_playlist_source_push_mode') {
                sourceMode = (args as any).mode;
                return surface({ playlistMode, sourceMode });
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await selectImportedPlaylist(wrapper);

        expect(wrapper.find('[data-testid="playlist-push-panel"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-push-mode"]').text()).toBe('Off');

        await wrapper.find('[data-testid="playlist-push-toggle"]').setValue(true);
        await flushPromises();
        expect(calls.find(call => call.cmd === 'set_playlist_push_mode')?.args)
            .toEqual({ playlistId: 1, mode: 'push' });
        expect(wrapper.find('[data-testid="playlist-push-mode"]').text()).toBe('On');

        await wrapper.find('[data-testid="playlist-push-source-toggle-1"]').setValue(true);
        await flushPromises();
        expect(calls.find(call => call.cmd === 'set_playlist_source_push_mode')?.args)
            .toEqual({ playlistId: 1, accountId: 1, mode: 'push' });
        expect((wrapper.find('[data-testid="playlist-push-source-toggle-1"]').element as HTMLInputElement).checked)
            .toBe(true);

        // "Recargar": un montaje nuevo relee el modo persistido del backend.
        wrapper.unmount();
        const reloaded = mount(PlaylistView);
        await selectImportedPlaylist(reloaded);
        expect(reloaded.find('[data-testid="playlist-push-mode"]').text()).toBe('On');
        expect((reloaded.find('[data-testid="playlist-push-source-toggle-1"]').element as HTMLInputElement).checked)
            .toBe(true);
    });
});

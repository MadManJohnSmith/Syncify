/**
 * PlaylistViewPush.spec.ts
 *
 * #422, #888: la ficha muestra qué cuentas tienen copia y si les faltan
 * cambios. Los interruptores solo activan ese aviso; enviar pasa siempre por la
 * vista previa. En `gana_proveedor` explica que es solo lectura.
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
    linked?: boolean;
    orphaned?: boolean;
    lastSyncedAt?: string | null;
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
        linked = true,
        orphaned = false,
        lastSyncedAt = status === 'synced' ? '2026-11-27 10:00:00' : null,
    } = options;
    return {
        playlist_id: 1,
        playlist_mode: playlistMode,
        conflict_mode: conflictMode,
        is_remote: isRemote,
        read_only: readOnly,
        sources: isRemote || !linked
            ? [{
                account_id: 1,
                service_name: 'spotify',
                account_label: 'Main account',
                push_mode: sourceMode,
                status,
                last_synced_at: lastSyncedAt,
                last_error: lastError,
                linked,
                orphaned,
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

describe('PlaylistView: copias en las cuentas (#422, #888)', () => {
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

    function mountWith(push: ReturnType<typeof surface>, extra: Record<string, unknown> = {}, playlist: object = PLAYLIST) {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd in extra) return extra[cmd];
            if (cmd === 'get_playlists') return [playlist];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist') return playlist;
            if (cmd === 'get_playlist_conflict_state') return conflictState(push.conflict_mode);
            if (cmd === 'list_playlist_conflict_reviews') return [];
            if (cmd === 'get_playlist_push_state') return push;
            return null;
        });
        return { wrapper: mount(PlaylistView, { attachTo: document.body }), calls };
    }

    it('«Review and send» abre la vista previa de esa cuenta y no envía nada', async () => {
        const { wrapper, calls } = mountWith(
            surface({ playlistMode: 'push', sourceMode: 'push', status: 'pending' }),
            {
                list_playlist_send_accounts: [{ account_id: 1, service_name: 'spotify', account_label: 'Main account', blocked_reason: null, status: 'pending' }],
                preview_playlist_send: new Promise(() => {}),
            },
        );
        await selectImportedPlaylist(wrapper);
        expect(wrapper.find('[data-testid="playlist-push-source-status-1"]').text()).toBe('Changes not sent');

        await wrapper.find('[data-testid="playlist-push-review-1"]').trigger('click');
        await flushPromises();

        expect(document.querySelector('[data-testid="send-playlist-preparing"]')).not.toBeNull();
        expect(calls.find(call => call.cmd === 'preview_playlist_send')?.args).toEqual({ playlistId: 1, accountId: 1 });
        expect(calls.some(call => call.cmd === 'confirm_playlist_send')).toBe(false);
        wrapper.unmount();
    });

    it('en «gana el proveedor» no se puede enviar a la fuente ni activar el aviso', async () => {
        const { wrapper } = mountWith(surface({ conflictMode: 'gana_proveedor', readOnly: true }));
        await selectImportedPlaylist(wrapper);

        expect(wrapper.find('[data-testid="playlist-push-readonly"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-push-toggle"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="playlist-push-source-toggle-1"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="playlist-push-review-1"]').exists()).toBe(false);
        wrapper.unmount();
    });

    it('el aviso ocupa una línea y el detalle, con el motivo de solo lectura, se abre a demanda', async () => {
        const { wrapper } = mountWith(surface({ conflictMode: 'gana_proveedor', readOnly: true }));
        await selectImportedPlaylist(wrapper);

        const summary = wrapper.get('[data-testid="playlist-push-summary"]');
        const details = wrapper.get('[data-testid="playlist-push-details"]');
        expect(summary.element.tagName).toBe('BUTTON');
        const status = wrapper.get('[data-testid="playlist-push-source-status-1"]').text();
        expect(summary.get('[data-testid="playlist-push-summary-status"]').text()).toBe(`Spotify · Main account · ${status}`);
        expect(summary.find('[data-testid="playlist-push-readonly-badge"]').exists()).toBe(true);
        expect(summary.attributes('aria-expanded')).toBe('false');
        expect(summary.attributes('aria-controls')).toBe(details.attributes('id'));
        expect(details.isVisible()).toBe(false);

        await summary.trigger('click');
        expect(summary.attributes('aria-expanded')).toBe('true');
        expect(details.isVisible()).toBe(true);
        expect(wrapper.get('[data-testid="playlist-push-readonly"]').isVisible()).toBe(true);
        wrapper.unmount();
    });

    it('cambiar un interruptor no pliega el detalle abierto', async () => {
        const { wrapper } = mountWith(surface(), { set_playlist_push_mode: surface({ playlistMode: 'push' }) });
        await selectImportedPlaylist(wrapper);
        await wrapper.get('[data-testid="playlist-push-summary"]').trigger('click');
        await wrapper.get('[data-testid="playlist-push-toggle"]').setValue(true);
        await flushPromises();
        expect(wrapper.get('[data-testid="playlist-push-mode"]').text()).toBe('On');
        expect(wrapper.get('[data-testid="playlist-push-details"]').isVisible()).toBe(true);
        wrapper.unmount();
    });

    it('un envío fallido abre el detalle con su error', async () => {
        const { wrapper } = mountWith(surface({ status: 'error', lastError: 'Spotify API error (500)' }));
        await selectImportedPlaylist(wrapper);
        expect(wrapper.get('[data-testid="playlist-push-source-error-1"]').isVisible()).toBe(true);
        wrapper.unmount();
    });

    it('nunca dice a la vez que no se envió nada y cuándo se envió', async () => {
        const statusOf = async (lastSyncedAt: string | null) => {
            const { wrapper } = mountWith(surface({ status: 'idle', lastSyncedAt }));
            await selectImportedPlaylist(wrapper);
            const text = wrapper.get('[data-testid="playlist-push-source-status-1"]').element.parentElement!.textContent!;
            wrapper.unmount();
            return text.trim();
        };
        const neverSent = await statusOf(null);
        const sent = await statusOf('2026-11-27 10:00:00');
        expect(sent).toContain(new Date('2026-11-27T10:00:00Z').toLocaleString());
        expect(sent).not.toContain(neverSent);
    });

    it('una copia enviada a otra cuenta se lista sin interruptor, con su error completo', async () => {
        const { wrapper } = mountWith(surface({
            isRemote: false,
            linked: false,
            status: 'error',
            lastError: 'Spotify API error (403): insufficient scope',
        }));
        await selectImportedPlaylist(wrapper);

        const row = wrapper.find('[data-testid="playlist-push-source-1"]');
        expect(row.find('.error-text').text()).toBe('Spotify API error (403): insufficient scope');
        expect(row.find('[data-testid="playlist-push-source-toggle-1"]').exists()).toBe(false);
        expect(row.find('[data-testid="playlist-push-review-1"]').exists()).toBe(true);
        wrapper.unmount();
    });

    it('una playlist a medias enseña cuántas pistas faltan; una completa no', async () => {
        const partial = mountWith(surface(), {}, { ...PLAYLIST, provider_track_total: 10 });
        await selectImportedPlaylist(partial.wrapper);
        expect(partial.wrapper.find('[data-testid="playlist-incomplete"]').text()).toBe('Incomplete (2 of 10)');
        expect(partial.wrapper.find('[data-testid="playlist-incomplete-1"]').text()).toBe('Incomplete (2 of 10)');
        partial.wrapper.unmount();

        const complete = mountWith(surface(), {}, { ...PLAYLIST, provider_track_total: null });
        await selectImportedPlaylist(complete.wrapper);
        expect(complete.wrapper.find('[data-testid="playlist-incomplete"]').exists()).toBe(false);
        complete.wrapper.unmount();
    });
});

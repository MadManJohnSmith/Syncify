/**
 * PlaylistViewConflicts.spec.ts
 *
 * #410: la primera edición local de una playlist remota pregunta entre
 * `editable` y `gana_local`; la elección persiste y los conflictos en
 * `needs_review` se ven y se resuelven sin pisar en silencio.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import { mockInvoke, resetMocks } from '../setup';
import { useDialog, useToast } from '@/composables/useToast';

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

const NAME_REVIEW = {
    id: 11,
    playlist_id: 1,
    playlist_name: 'Imported Mix',
    service_name: 'spotify',
    conflict_kind: 'name',
    local_value: 'Mi nombre',
    provider_value: 'Nombre del proveedor',
    status: 'needs_review',
    created_at: '2026-11-27 10:00:00',
    updated_at: '2026-11-27 10:00:00',
    resolved_at: null,
    local_track_ids: null,
    provider_track_ids: null,
};

function state(mode: string, pending: unknown[] = []) {
    return {
        playlist_id: 1,
        conflict_mode: mode,
        service_name: 'spotify',
        is_remote: true,
        requires_mode_choice: mode === 'gana_proveedor',
        pending_reviews: pending,
    };
}

function bodyElement(testId: string): HTMLElement | null {
    return document.body.querySelector(`[data-testid="${testId}"]`);
}

async function selectImportedPlaylist(wrapper: any) {
    await flushPromises();
    const item = wrapper.findAll('.group').find((el: any) => el.text().includes('Imported Mix'));
    expect(item).toBeDefined();
    await item!.trigger('click');
    await flushPromises();
}

describe('PlaylistView conflict mode (#410)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it.each([
        {
            label: 'elegir modo persiste y guarda',
            name: 'Mi nombre local',
            choice: 'conflict-mode-editable',
        },
        {
            label: 'cancelar no guarda ni persiste',
            name: 'No se guarda',
            choice: 'conflict-mode-cancel',
        },
    ])('la primera edición pide elección ($label)', async ({ label, name, choice }) => {
        let mode = 'gana_proveedor';
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist') return PLAYLIST;
            if (cmd === 'get_playlist_conflict_state') return state(mode);
            if (cmd === 'list_playlist_conflict_reviews') return [];
            if (cmd === 'set_playlist_conflict_mode') {
                mode = (args as any).mode;
                return state(mode);
            }
            if (cmd === 'update_playlist') {
                return { ...PLAYLIST, name: (args as any).name };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await selectImportedPlaylist(wrapper);

        const nameHeading = wrapper.find('[data-testid="playlist-name-heading"]');
        expect(nameHeading.text()).toBe('Imported Mix');
        await nameHeading.trigger('click');
        await flushPromises();

        const nameInput = wrapper.find('[data-testid="playlist-name-input"]');
        expect(nameInput.exists()).toBe(true);
        await nameInput.setValue(name);
        await nameInput.trigger('blur');
        await flushPromises();

        // The edit did not reach the backend before the choice.
        expect(calls.find(call => call.cmd === 'update_playlist')).toBeUndefined();
        expect(bodyElement('playlist-conflict-mode-dialog')).not.toBeNull();

        bodyElement(choice)!.click();
        await flushPromises();

        if (choice === 'conflict-mode-cancel') {
            expect(bodyElement('playlist-conflict-mode-dialog')).toBeNull();
            expect(calls.find(call => call.cmd === 'update_playlist')).toBeUndefined();
            expect(calls.find(call => call.cmd === 'set_playlist_conflict_mode')).toBeUndefined();
            expect(wrapper.find('[data-testid="playlist-name-heading"]').text()).toBe('Imported Mix');
            return;
        }

        const setCall = calls.find(call => call.cmd === 'set_playlist_conflict_mode');
        expect(setCall?.args).toEqual({ playlistId: 1, mode: 'editable' });
        const updateCall = calls.find(call => call.cmd === 'update_playlist');
        expect(updateCall?.args).toEqual({ id: 1, name: 'Mi nombre local' });
        expect(bodyElement('playlist-conflict-mode-dialog')).toBeNull();

        // The persisted mode stops the warning on the next edit, even in a new mount.
        await wrapper.find('[data-testid="playlist-name-heading"]').trigger('click');
        await flushPromises();
        const secondInput = wrapper.find('[data-testid="playlist-name-input"]');
        await secondInput.setValue('Otro nombre');
        await secondInput.trigger('blur');
        await flushPromises();
        expect(bodyElement('playlist-conflict-mode-dialog')).toBeNull();
        expect(calls.filter(call => call.cmd === 'update_playlist')).toHaveLength(2);
    });
});

describe('PlaylistView conflict reviews (#410)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    // P-17: «Provider wins» pisa las ediciones locales: se confirma antes.
    it.each([
        { answer: null, applied: false },
        { answer: 'confirm', applied: true },
    ])('asks before switching to Provider wins (answer: $answer)', async ({ answer, applied }) => {
        const setCalls: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist') return PLAYLIST;
            if (cmd === 'get_playlist_conflict_state') return state('editable');
            if (cmd === 'list_playlist_conflict_reviews') return [];
            if (cmd === 'set_playlist_conflict_mode') {
                setCalls.push(args);
                return state((args as any).mode);
            }
            return null;
        });
        const wrapper = mount(PlaylistView);
        await selectImportedPlaylist(wrapper);
        const dialog = useDialog();

        const select = wrapper.get('[data-testid="playlist-conflict-mode-select"]');
        await select.setValue('gana_proveedor');
        await flushPromises();
        expect(dialog.activeDialog.value?.variant).toBe('danger');
        expect(dialog.activeDialog.value?.message?.includes('Imported Mix')).toBe(true);
        dialog.resolveDialog(answer);
        await flushPromises();

        if (applied) {
            expect(setCalls).toEqual([{ playlistId: 1, mode: 'gana_proveedor' }]);
        } else {
            expect(setCalls).toHaveLength(0);
            expect((select.element as HTMLSelectElement).value).toBe('editable');
        }
    });

    // P-11: tras reordenar, «Remove» usa la posición nueva de la fila.
    it('removes the occurrence at its new position after a drag reorder', async () => {
        const removeCalls: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') {
                return { ...PAGE, tracks: PAGE.tracks.map((t, i) => ({ ...t, position: i })) };
            }
            if (cmd === 'get_playlist') return PLAYLIST;
            if (cmd === 'get_playlist_conflict_state') return state('gana_local');
            if (cmd === 'list_playlist_conflict_reviews') return [];
            if (cmd === 'reorder_playlist_tracks') return null;
            if (cmd === 'remove_from_playlist') {
                removeCalls.push(args);
                return 1;
            }
            return null;
        });
        const wrapper = mount(PlaylistView);
        await selectImportedPlaylist(wrapper);

        const rows = () => wrapper.findAll('.track-row');
        expect(rows()).toHaveLength(2);
        const payload = JSON.stringify({ track: { id: 301, position: 0, rowKey: '301:p0' }, index: 0 });
        await rows()[1].trigger('drop', { dataTransfer: { getData: () => payload } });
        await flushPromises();
        expect(rows()[1].attributes('data-track-id')).toBe('301');

        await rows()[1].get('button[title="Remove from playlist"]').trigger('click');
        await flushPromises();
        expect(removeCalls[0]).toEqual({ playlistId: 1, occurrences: [{ trackId: 301, position: 1 }] });
    });

    // P-24: el aviso de sync dice el motivo de cada cuenta y ofrece Accounts.
    it('says why each account failed to sync its playlists', async () => {
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_accounts') {
                return [
                    { id: 1, service_id: 1, service_name: 'tidal', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                    { id: 2, service_id: 2, service_name: 'qobuz', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                ];
            }
            if (cmd === 'sync_account_scope') {
                if ((args as any).accountId === 1) throw new Error('Missing access token for Tidal');
                return { service: 'qobuz', success: false, message: 'Sync failed for qobuz: 1 item(s) could not be imported', errors: ['', 'Qobuz API timed out'] };
            }
            if (cmd === 'list_playlist_conflict_reviews') return [];
            return null;
        });
        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.get('[data-testid="playlists-sync"]').trigger('click');
        await flushPromises();
        const t = useToast().toasts.value.find((x) => x.title === 'Playlist sync incomplete');
        expect(t?.description?.includes('tidal: Missing access token for Tidal (reconnect it in Accounts)')).toBe(true);
        expect(t?.description?.includes('qobuz: Qobuz API timed out')).toBe(true);
        expect(t?.actions?.[0]?.route).toBe('/accounts');
    });

    it('lists needs_review conflicts globally and resolves them explicitly', async () => {
        let pending = [NAME_REVIEW];
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist') return PLAYLIST;
            if (cmd === 'get_playlist_conflict_state') return state('editable', pending);
            if (cmd === 'list_playlist_conflict_reviews') return pending;
            if (cmd === 'resolve_playlist_conflict_review') {
                pending = [];
                return { ...NAME_REVIEW, status: 'resolved_provider', resolved_at: 'now' };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();

        const openButton = wrapper.find('[data-testid="playlist-conflicts-button"]');
        expect(openButton.exists()).toBe(true);
        expect(openButton.text()).toContain('Playlist conflicts (1)');
        await openButton.trigger('click');
        await flushPromises();

        const dialog = document.body.querySelector('[data-testid="playlist-conflict-reviews-dialog"]');
        expect(dialog).not.toBeNull();
        expect(document.body.textContent).toContain('Mi nombre');
        expect(document.body.textContent).toContain('Nombre del proveedor');

        bodyElement('conflict-use-provider-11')!.click();
        await flushPromises();

        const resolveCall = calls.find(call => call.cmd === 'resolve_playlist_conflict_review');
        expect(resolveCall?.args).toEqual({
            reviewId: 11,
            resolution: 'provider',
            seenProviderValue: NAME_REVIEW.provider_value,
        });
        expect(document.body.querySelector('[data-testid="playlist-conflict-reviews-dialog"]')).toBeNull();
        expect(wrapper.find('[data-testid="playlist-conflicts-button"]').exists()).toBe(false);
    });
});

describe('PlaylistView refresh from provider (#78)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    function install(remote: boolean, sources: unknown[]) {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist') return PLAYLIST;
            if (cmd === 'get_playlist_conflict_state') return { ...state('editable'), is_remote: remote };
            if (cmd === 'list_playlist_conflict_reviews') return [];
            if (cmd === 'refresh_playlist') return { playlist_id: 1, scope: 'playlist', sources };
            return null;
        });
        return calls;
    }

    it('refreshes only the selected playlist and reloads its tracks', async () => {
        const calls = install(true, [
            { account_id: 1, service: 'spotify', status: 'completed', message: 'ok', playlists_refreshed: 1, tracks_imported: 1, errors: [] },
        ]);
        const wrapper = mount(PlaylistView);
        await selectImportedPlaylist(wrapper);

        const button = wrapper.find('[data-testid="playlist-refresh-button"]');
        expect(button.exists()).toBe(true);
        const loadsBefore = calls.filter(call => call.cmd === 'get_local_playlist_tracks').length;
        await button.trigger('click');
        await flushPromises();

        const refresh = calls.filter(call => call.cmd === 'refresh_playlist');
        expect(refresh).toHaveLength(1);
        expect(refresh[0].args).toEqual({ playlistId: 1 });
        // Ni sync de servicio ni de cuenta: solo esta playlist.
        expect(calls.some(call => call.cmd === 'sync_service' || call.cmd === 'sync_account_scope')).toBe(false);
        expect(calls.filter(call => call.cmd === 'get_local_playlist_tracks').length).toBeGreaterThan(loadsBefore);
    });
});


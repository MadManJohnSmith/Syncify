/**
 * SendPlaylistDialog.spec.ts (#888)
 *
 * La regla que protege: ninguna cuenta recibe nada sin una vista previa y la
 * casilla marcada, y lo que no se envió o se envió a medias se dice.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils';
import SendPlaylistDialog from '@/components/playlists/SendPlaylistDialog.vue';
import { useEventBus } from '@/composables/useEventBus';
import type { PlaylistSendPreview, PlaylistSendResult } from '@/api/types';
import { mockInvoke, resetMocks } from '../setup';

const QOBUZ = { account_id: 3, service_name: 'qobuz', account_label: 'Main', blocked_reason: null, status: 'idle', last_sent_at: null, last_error: null };
const SPOTIFY = { ...QOBUZ, account_id: 4, service_name: 'spotify', blocked_reason: 'Reconnect this account in Accounts to grant it.' };

function plan(overrides: Partial<PlaylistSendPreview> = {}): PlaylistSendPreview {
    return {
        preview_id: 'p1',
        playlist_id: 7,
        playlist_name: 'Mix',
        account_id: 3,
        service_name: 'qobuz',
        account_label: 'Main',
        creates_playlist: true,
        replaces_missing: false,
        remote_name: null,
        renames_playlist: false,
        name_stays: false,
        same_name_exists: false,
        total_tracks: 3,
        already_there: 0,
        to_add_count: 2,
        to_add: [
            { track_id: 1, title: 'One', artist: 'A', matched_by: 'isrc', error: null },
            { track_id: 2, title: 'Two', artist: 'B', matched_by: 'metadata', error: null },
        ],
        approximate_count: 1,
        unmatched_count: 1,
        unmatched: [{ track_id: 3, title: 'Three', artist: 'C', matched_by: null, error: null }],
        only_on_service: 0,
        removed_on_service: 0,
        has_changes: true,
        ...overrides,
    };
}

function sent(overrides: Partial<PlaylistSendResult> = {}): PlaylistSendResult {
    return {
        playlist_id: 7,
        account_id: 3,
        service_name: 'qobuz',
        account_label: 'Main',
        created: true,
        renamed: false,
        added: 2,
        requested: 2,
        not_found: 1,
        remote_total: 2,
        expected_total: 2,
        error: null,
        ...overrides,
    };
}

const find = <T extends HTMLElement = HTMLElement>(id: string) => document.querySelector<T>(`[data-testid="${id}"]`);

async function click(id: string) {
    find(id)!.click();
    await flushPromises();
}

describe('SendPlaylistDialog (#888)', () => {
    let wrapper: VueWrapper | null = null;
    let calls: { cmd: string; args: unknown }[] = [];

    function open(answers: Record<string, (args: any) => unknown>, accountId: number | null = null) {
        calls = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (answers[cmd]) return answers[cmd](args);
            if (cmd === 'list_playlist_send_accounts') return [QOBUZ, SPOTIFY];
            return null;
        });
        wrapper = mount(SendPlaylistDialog, {
            props: { open: true, playlistId: 7, playlistName: 'Mix', accountId },
            attachTo: document.body,
        });
        return flushPromises();
    }

    const confirms = () => calls.filter(call => call.cmd === 'confirm_playlist_send');

    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    afterEach(() => {
        wrapper?.unmount();
        wrapper = null;
        document.body.innerHTML = '';
    });

    it('solo envía tras la vista previa y la casilla, y manda el id de esa vista previa', async () => {
        await open({
            preview_playlist_send: () => plan(),
            confirm_playlist_send: () => sent(),
        });
        await click('send-playlist-account-3');

        expect(find('send-playlist-outcome')!.textContent).toBe('A new private playlist, “Mix”, will be created with 2 tracks.');
        expect(find('send-playlist-unmatched')!.textContent).toContain('Three — C');
        const submit = find<HTMLButtonElement>('send-playlist-submit')!;
        expect(submit.disabled).toBe(true);
        submit.click();
        await flushPromises();
        expect(confirms()).toHaveLength(0);

        const box = find<HTMLInputElement>('send-playlist-confirm')!;
        expect(box.closest('label')!.textContent).toContain('Qobuz · Main');
        box.click();
        await flushPromises();
        await click('send-playlist-submit');

        expect(confirms().map(call => call.args)).toEqual([{ previewId: 'p1' }]);
        expect(find('send-playlist-result')!.textContent).toContain('Created on Qobuz with 2 tracks.');
        expect(wrapper!.emitted('sent')).toHaveLength(1);
    });

    it('una cuenta sin permiso explica por qué y no se puede elegir', async () => {
        await open({});
        const button = find<HTMLButtonElement>('send-playlist-account-4')!;
        expect(button.disabled).toBe(true);
        expect(button.textContent).toContain(SPOTIFY.blocked_reason);
    });

    it('sin nada que enviar no ofrece confirmar', async () => {
        await open({
            preview_playlist_send: () => plan({
                creates_playlist: false, remote_name: 'Mix', to_add_count: 0, to_add: [], approximate_count: 0,
                already_there: 3, unmatched_count: 0, unmatched: [], has_changes: false,
            }),
        }, 3);
        expect(find('send-playlist-outcome')!.textContent).toBe('“Mix” already has everything. There is nothing to send.');
        expect(find('send-playlist-confirm')).toBeNull();
        expect(find('send-playlist-submit')).toBeNull();
    });

    it('si ninguna pista está en el servicio no promete crear una playlist', async () => {
        await open({
            preview_playlist_send: () => plan({ to_add_count: 0, to_add: [], has_changes: false }),
        }, 3);
        expect(find('send-playlist-outcome')!.textContent).toBe("Nothing to send: the missing tracks aren't available on Qobuz.");
    });

    it('elegir otra cuenta espera a que se cancele la vista previa anterior', async () => {
        let cancelled: () => void = () => {};
        await open({
            preview_playlist_send: () => plan(),
            cancel_playlist_send_preview: () => new Promise<void>(resolve => { cancelled = resolve; }),
        }, 3);
        [...document.querySelectorAll('button')].find(item => item.textContent?.includes('Choose another account'))!.click();
        await flushPromises();
        expect(find('send-playlist-account-3')).toBeNull();

        cancelled();
        await flushPromises();
        expect(find('send-playlist-account-3')).not.toBeNull();
    });

    it('detener la búsqueda la cancela y descarta la respuesta tardía', async () => {
        let resolvePreview: (value: PlaylistSendPreview) => void = () => {};
        await open({ preview_playlist_send: () => new Promise(resolve => { resolvePreview = resolve; }) }, 3);

        await useEventBus().emit('playlist-send-progress', { playlist_id: 7, account_id: 3, done: 5, total: 20 });
        await flushPromises();
        expect(find('send-playlist-preparing')!.textContent).toContain('Looking up track 5 of 20 on Qobuz');

        await click('send-playlist-stop');
        resolvePreview(plan());
        await flushPromises();

        expect(calls.some(call => call.cmd === 'cancel_playlist_send_preview')).toBe(true);
        expect(find('send-playlist-preview')).toBeNull();
        expect(find('send-playlist-account-3')).not.toBeNull();
    });

    it('un envío a medias dice cuántas llegaron y vuelve a pasar por la vista previa', async () => {
        await open({
            preview_playlist_send: () => plan(),
            confirm_playlist_send: () => sent({ added: 1, error: 'Qobuz API error (500): boom' }),
        }, 3);
        find<HTMLInputElement>('send-playlist-confirm')!.click();
        await flushPromises();
        await click('send-playlist-submit');

        const text = find('send-playlist-result')!.textContent!;
        expect(text).toContain('Qobuz API error (500): boom');
        expect(text).toContain('1 of 2 tracks reached Qobuz.');

        await click('send-playlist-review-again');
        expect(find('send-playlist-preview')).not.toBeNull();
        expect(find<HTMLInputElement>('send-playlist-confirm')!.checked).toBe(false);
        expect(confirms()).toHaveLength(1);
    });

    it('avisa si el servicio aceptó el envío pero lista menos pistas', async () => {
        await open({
            preview_playlist_send: () => plan(),
            confirm_playlist_send: () => sent({ remote_total: 1 }),
        }, 3);
        find<HTMLInputElement>('send-playlist-confirm')!.click();
        await flushPromises();
        await click('send-playlist-submit');
        expect(find('send-playlist-skipped')!.textContent).toContain('Qobuz now lists 1 track and 2 were expected');
    });

    it('muestra Untitled playlist cuando el nombre real está vacío', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'list_playlist_send_accounts') return [QOBUZ];
            if (cmd === 'preview_playlist_send') {
                return plan({ playlist_name: '   ', remote_name: null, creates_playlist: true });
            }
            return null;
        });
        const mounted = mount(SendPlaylistDialog, {
            attachTo: document.body,
            props: { open: true, playlistId: 7, playlistName: '   ', accountId: null },
        });
        await flushPromises();
        expect(document.body.textContent).toContain('Choose where to send “Untitled playlist”.');

        await click('send-playlist-account-3');
        expect(find('send-playlist-outcome')!.textContent).toContain(
            'A new private playlist, “Untitled playlist”, will be created with 2 tracks.',
        );
        mounted.unmount();
    });
});

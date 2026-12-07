/**
 * NT-01..NT-04 regression tests for the notification pipeline:
 *
 * NT-01: a notification carries a semantic action, and the same action is
 *        available from the notification center after the popup disappears.
 * NT-02: per-track popups are aggregated by batch key (one popup, no loss of
 *        the individual history entries, failures never suppressed).
 * NT-03: the taxonomy decides category, criticality, actions and suppression.
 * NT-04: classification is asserted directly on the exported plans.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { useNotificationListener, planDownloadNotification, NAVIGATE_EVENT } from '@/composables/useNotificationListener';
import { useToast } from '@/composables/useToast';
import { TauriEvents } from '@/api/tauri';
import { resetMocks, emitMockEvent } from '../setup';

vi.mock('@/api/library', () => ({
    retryFailed: vi.fn(async () => 3),
}));

describe('useNotificationListener — Rust events without listeners (IN-2)', () => {
    let toast: ReturnType<typeof useToast>;

    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        toast = useToast();
        toast.toasts.value.forEach((t) => toast.dismiss(t.id));
    });

    it('unlistens every registered event on stopListening', async () => {
        const listener = useNotificationListener();
        await listener.startListening();
        expect(listener.isListening.value).toBe(true);

        listener.stopListening();
        expect(listener.isListening.value).toBe(false);

        // Events emitted after stopListening must not produce toasts.
        const before = toast.toasts.value.length;
        emitMockEvent(TauriEvents.WORKER_FATAL, { message: 'late event', restart_count: 3 });
        expect(toast.toasts.value.length).toBe(before);
    });
});

describe('NT-01..NT-04 — notification taxonomy and actions', () => {
    let toast: ReturnType<typeof useToast>;

    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        toast = useToast();
        toast.toasts.value.forEach(t => toast.dismiss(t.id));
        toast.clearAllHistory();
        toast.setPopupPreference('download', true);
        toast.setPopupPreference('sync', false);
    });

    it('does not offer a retry the backend would skip (auth / rejected quality)', () => {
        // worker.rs:1781-1792 stamps the taxonomy verdict; retry_failed skips
        // these, so the action becomes the one that really resolves it.
        const auth = planDownloadNotification('error', { queue_id: 1, status: 'requires_auth' });
        expect(auth.actions.map(a => a.route)).toEqual(['/downloads?filter=failed', '/accounts']);
        const quality = planDownloadNotification('error', { queue_id: 1, status: 'rejected_quality' });
        expect(quality.actions.map(a => a.route)).toEqual(['/downloads?filter=failed', '/settings']);
    });

    it('does not duplicate a failed track: service failure is ignored after AppNotification', async () => {
        const listener = useNotificationListener();
        await listener.startListening();
        // worker.rs:1772-1781 emits BOTH AppNotification(Error) and
        // ServiceNotification(error). Two popups for one failure is the
        // duplicate the taxonomy documents, so both must land in the same batch.
        emitMockEvent(TauriEvents.NOTIFICATION, {
            kind: 'error', title: 'Download Failed', message: 'Track unavailable',
            category: 'download', metadata: { queue_id: 5, status: 'not_found' },
        });
        emitMockEvent(TauriEvents.SERVICE_NOTIFICATION, {
            service: 'qobuz', operation: 'download', kind: 'not_found', severity: 'error',
            message: 'Failed Track - Track unavailable',
        });
        expect(toast.toasts.value.length).toBe(1);
        expect(toast.toasts.value[0].type).toBe('error');
        expect(toast.history.value.length).toBe(1);
        expect(toast.toasts.value[0].batchCount).toBe(1);
    });

    it('aggregates failed tracks separately and never suppresses critical errors', async () => {
        const listener = useNotificationListener();
        await listener.startListening();
        toast.setPopupPreference('download', false);
        for (let i = 0; i < 3; i++) {
            emitMockEvent(TauriEvents.NOTIFICATION, {
                kind: 'error', title: 'Download Failed', message: `Track ${i} unavailable`,
                category: 'download', metadata: { queue_id: i, status: 'not_found' },
            });
        }
        expect(toast.toasts.value.length).toBe(1);
        expect(toast.toasts.value[0].type).toBe('error');
        expect(toast.toasts.value[0].batchCount).toBe(3);
        expect(toast.history.value.length).toBe(3);
        expect(toast.history.value[0].actionRoute).toBe('/downloads?filter=failed');
        // Noncritical successes are muted but still in the center.
        emitMockEvent(TauriEvents.NOTIFICATION, {
            kind: 'success', title: 'Download Complete', message: 'Saved', category: 'download',
        });
        expect(toast.toasts.value.length).toBe(1);
        expect(toast.history.value.length).toBe(4);
        expect(toast.history.value[0].title).toBe('Download Complete');
    });

    it('retains a semantic history action after popup dismissal and dispatches navigation', async () => {
        const listener = useNotificationListener();
        await listener.startListening();
        const nav = vi.fn();
        window.addEventListener(NAVIGATE_EVENT, nav);
        try {
            emitMockEvent(TauriEvents.STALE_CREDENTIALS_PURGED, {
                purged_count: 1, services: ['tidal'], message: 'Please reconnect',
            });
            const entry = toast.history.value[0];
            expect(entry.actionLabel).toBe('Go to accounts');
            expect(entry.actionRoute).toBe('/accounts');
            const toastId = toast.toasts.value[0].id;
            toast.dismiss(toastId);
            expect(toast.runHistoryAction(entry.id)).toBe(true);
            await Promise.resolve();
            expect(nav).toHaveBeenCalledTimes(1);
            expect((nav.mock.calls[0][0] as CustomEvent).detail.route).toBe('/accounts');
        } finally {
            window.removeEventListener(NAVIGATE_EVENT, nav);
        }
    });

    it('reads the real backend tray preference instead of a second store (NT-03)', () => {
        // `TraySettings` is the same KV table worker.rs:1623 already consults
        // through `notification_category_enabled`, so muting "download
        // complete" in Settings must mute the popup here too.
        toast.applyTrayPreferences({
            notify_download_complete: false,
            notify_sync_complete: false,
            notify_updates: false,
        });
        expect(toast.isPopupEnabled('download')).toBe(false);
        expect(toast.isPopupEnabled('enrichment')).toBe(false);
        expect(toast.isPopupEnabled('sync')).toBe(false);
        expect(toast.isPopupEnabled('backup')).toBe(false);
        // `system` is never gated by a per-category toggle.
        expect(toast.isPopupEnabled('system')).toBe(true);

        const id = toast.notify({
            type: 'success', title: 'Saved', category: 'download', batchKey: 'download:completed',
        });
        expect(id).toBeNull();
        expect(toast.toasts.value.length).toBe(0);
        expect(toast.history.value[0].title).toBe('Saved');

        // Re-enabling in the backend turns the popup back on.
        toast.applyTrayPreferences({
            notify_download_complete: true,
            notify_sync_complete: true,
            notify_updates: true,
        });
        expect(toast.isPopupEnabled('download')).toBe(true);
    });
});

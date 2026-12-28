/**
 * SettingsSyncScheduler.spec.ts — #464.
 *
 * La vista muestra el próximo turno de cada cuenta y pausa o reanuda el
 * auto-sync a través del wrapper, nunca con `invoke` directo.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import SettingsSync from '@/views/settings/SettingsSync.vue';
import type { SyncSchedulerState } from '@/api/types/syncScheduler';
import { mockInvoke, resetMocks } from '../setup';

const runningState: SyncSchedulerState = {
    auto_sync_enabled: true,
    paused: false,
    pause_cause: null,
    accounts: [
        {
            account_id: 2,
            service: 'qobuz',
            display_name: 'Qobuz User',
            next_run: '2026-12-01T10:30:00Z',
            paused: false,
            pause_cause: null,
            consecutive_failures: 0,
        },
        {
            account_id: 5,
            service: 'tidal',
            display_name: null,
            next_run: '2026-12-02T08:00:00Z',
            paused: false,
            pause_cause: null,
            consecutive_failures: 2,
        },
    ],
    templates: [
        {
            template_id: 7,
            name: 'Daily Mix',
            source_service: 'spotify',
            destination_service: 'qobuz',
            next_run: '2026-12-01T12:00:00Z',
            paused: false,
            pause_cause: null,
            consecutive_failures: 0,
            last_failure: null,
            needs_reauth: false,
        },
    ],
};

const pausedState: SyncSchedulerState = {
    ...runningState,
    paused: true,
    pause_cause: 'user_paused',
    accounts: runningState.accounts.map(account => ({
        ...account,
        paused: true,
        pause_cause: 'user_paused',
    })),
};

const syncSettings = {
    id: 1,
    auto_sync_enabled: true,
    sync_interval_value: 24,
    sync_interval_unit: 'hours',
    sync_on_startup: false,
    background_download: true,
    max_concurrent_downloads: 3,
    rate_limit_delay_ms: 500,
    pause_on_metered: true,
    pause_on_low_battery: true,
};

function settingsHandler(command: string): unknown {
    if (command === 'get_sync_settings') return syncSettings;
    if (command === 'get_service_preferences') return [];
    if (command === 'get_service_sync_settings') return [];
    return null;
}

async function mountView() {
    const wrapper = mount(SettingsSync);
    await flushPromises();
    return wrapper;
}

describe('SettingsSync scheduler section (#464)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('informa del fallo al pausar y conserva el estado anterior', async () => {
        mockInvoke(command => {
            if (command === 'get_sync_scheduler_state') return runningState;
            if (command === 'pause_auto_sync') throw new Error('scheduler offline');
            return settingsHandler(command);
        });

        const wrapper = await mountView();
        await wrapper.get('[data-testid="scheduler-toggle"]').trigger('click');
        await flushPromises();

        expect(wrapper.get('[data-testid="scheduler-error"]').text())
            .toContain('scheduler offline');
        expect(wrapper.get('[data-testid="scheduler-status"]').text()).toBe('Running');
        expect(wrapper.get('[data-testid="scheduler-toggle"]').text())
            .toBe('Pause automatic sync');
    });
});

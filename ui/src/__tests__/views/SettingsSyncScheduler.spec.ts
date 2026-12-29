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

const confirmMock = vi.hoisted(() => vi.fn().mockResolvedValue(true));
vi.mock('@/composables/useToast', async (importOriginal) => {
    const actual = await importOriginal<typeof import('@/composables/useToast')>();
    return { ...actual, confirm: confirmMock };
});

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

    it('oculta el mensaje de cuentas vacías cuando hay plantillas programadas activas', async () => {
        const templatesOnlyState: SyncSchedulerState = {
            ...runningState,
            accounts: [],
        };
        mockInvoke(command => {
            if (command === 'get_sync_scheduler_state') return templatesOnlyState;
            return settingsHandler(command);
        });

        const wrapper = await mountView();
        expect(wrapper.find('[data-testid="scheduler-empty"]').exists()).toBe(false);
        expect(wrapper.text()).not.toMatch(/No accounts are scheduled yet/i);
        expect(wrapper.findAll('[data-testid="scheduler-template"]')).toHaveLength(1);
    });

    it('muestra mensaje combinado cuando ni cuentas ni plantillas están programadas', async () => {
        const emptyState: SyncSchedulerState = {
            ...runningState,
            accounts: [],
            templates: [],
        };
        mockInvoke(command => {
            if (command === 'get_sync_scheduler_state') return emptyState;
            return settingsHandler(command);
        });

        const wrapper = await mountView();
        expect(wrapper.find('[data-testid="scheduler-empty"]').exists()).toBe(true);
    });

    it('traduce last_failure a lenguaje natural sin códigos snake_case y muestra Reconnect en auth_expired', async () => {
        const failingState: SyncSchedulerState = {
            ...runningState,
            accounts: [],
            templates: [
                {
                    template_id: 7,
                    name: 'Auth Broken',
                    source_service: 'spotify',
                    destination_service: 'qobuz',
                    next_run: null,
                    paused: false,
                    pause_cause: null,
                    consecutive_failures: 2,
                    last_failure: 'auth_expired',
                    needs_reauth: true,
                    schedule_enabled: true,
                },
                {
                    template_id: 8,
                    name: 'Provider Down',
                    source_service: 'tidal',
                    destination_service: 'qobuz',
                    next_run: '2026-12-01T14:00:00Z',
                    paused: false,
                    pause_cause: null,
                    consecutive_failures: 1,
                    last_failure: 'provider_unavailable',
                    needs_reauth: false,
                    schedule_enabled: true,
                },
            ],
        };
        mockInvoke(command => {
            if (command === 'get_sync_scheduler_state') return failingState;
            return settingsHandler(command);
        });

        const wrapper = await mountView();
        const rows = wrapper.findAll('[data-testid="scheduler-template"]');
        expect(rows).toHaveLength(2);

        const authFailure = rows[0].get('[data-testid="scheduler-template-failure"]').text();
        expect(authFailure).toMatch(/Session expired/i);
        expect(authFailure).not.toMatch(/auth_expired/);
        expect(rows[0].get('[data-testid="scheduler-template-retries"]').text()).toMatch(/2 failed attempts/);
        expect(rows[0].find('[data-testid="scheduler-template-reconnect"]').exists()).toBe(true);

        const providerFailure = rows[1].get('[data-testid="scheduler-template-failure"]').text();
        expect(providerFailure).toMatch(/Service temporarily unavailable/i);
        expect(providerFailure).not.toMatch(/provider_unavailable/);
        expect(rows[1].find('[data-testid="scheduler-template-reconnect"]').exists()).toBe(false);
    });

    it('ejecuta Run now, Pause/Resume y Delete desde la fila de plantilla y refresca el scheduler', async () => {
        const calls: Array<{ command: string; args?: Record<string, unknown> }> = [];
        let state: SyncSchedulerState = {
            ...runningState,
            accounts: [],
            templates: [
                {
                    ...runningState.templates[0],
                    schedule_enabled: true,
                },
            ],
        };

        let resolveRun: ((value: string) => void) | null = null;
        mockInvoke((command, args) => {
            calls.push({ command, args });
            if (command === 'get_sync_scheduler_state') return state;
            if (command === 'run_scheduled_migration_template_now') {
                return new Promise<string>(resolve => {
                    resolveRun = resolve;
                });
            }
            if (command === 'set_migration_template_schedule_enabled') {
                const enabled = Boolean(args?.enabled);
                state = {
                    ...state,
                    templates: state.templates.map(t => ({
                        ...t,
                        schedule_enabled: enabled,
                        paused: !enabled,
                    })),
                };
                return enabled;
            }
            if (command === 'delete_migration_template') {
                state = { ...state, templates: [] };
                return 'Template deleted';
            }
            return settingsHandler(command);
        });

        const wrapper = await mountView();
        const runBtn = wrapper.get('[data-testid="scheduler-template-run"]');
        const toggleBtn = wrapper.get('[data-testid="scheduler-template-toggle"]');

        // Trigger Run now and verify buttons disable while in flight
        await runBtn.trigger('click');
        expect((runBtn.element as HTMLButtonElement).disabled).toBe(true);
        expect((toggleBtn.element as HTMLButtonElement).disabled).toBe(true);

        resolveRun!('job-42');
        await flushPromises();
        expect((runBtn.element as HTMLButtonElement).disabled).toBe(false);
        expect(calls.some(c => c.command === 'run_scheduled_migration_template_now' && c.args?.templateId === 7)).toBe(true);

        // Pause
        expect(toggleBtn.text().trim()).toBe('Pause');
        await toggleBtn.trigger('click');
        await flushPromises();
        expect(calls.some(c => c.command === 'set_migration_template_schedule_enabled' && c.args?.enabled === false)).toBe(true);
        expect(wrapper.get('[data-testid="scheduler-template-toggle"]').text().trim()).toBe('Resume');

        // Resume
        await wrapper.get('[data-testid="scheduler-template-toggle"]').trigger('click');
        await flushPromises();
        expect(calls.some(c => c.command === 'set_migration_template_schedule_enabled' && c.args?.enabled === true)).toBe(true);
        expect(wrapper.get('[data-testid="scheduler-template-toggle"]').text().trim()).toBe('Pause');

        // Delete with confirmation
        confirmMock.mockResolvedValueOnce(true);
        await wrapper.get('[data-testid="scheduler-template-delete"]').trigger('click');
        await flushPromises();
        expect(confirmMock).toHaveBeenCalledTimes(1);
        expect(calls.some(c => c.command === 'delete_migration_template' && c.args?.templateId === 7)).toBe(true);
        expect(wrapper.findAll('[data-testid="scheduler-template"]')).toHaveLength(0);
    });

    it('muestra una alerta de error si falla Run now en una plantilla', async () => {
        mockInvoke(command => {
            if (command === 'get_sync_scheduler_state') return runningState;
            if (command === 'run_scheduled_migration_template_now') {
                throw new Error('token expired');
            }
            return settingsHandler(command);
        });

        const wrapper = await mountView();
        await wrapper.get('[data-testid="scheduler-template-run"]').trigger('click');
        await flushPromises();

        const errorEl = wrapper.get('[data-testid="scheduler-error"]');
        expect(errorEl.attributes('role')).toBe('alert');
        expect(errorEl.text()).toMatch(/token expired/);
    });
});

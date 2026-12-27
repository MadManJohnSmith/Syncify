/**
 * DisambiguationRepairReviewModal.spec.ts
 * S143B/S159: dry-run plan review and confirmed apply for retroactive track version
 * disambiguation repair (audio + LRC sidecar renames with SHA-256 rollback guardrails).
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import DisambiguationRepairReviewModal from '@/components/DisambiguationRepairReviewModal.vue';
import { useGlobalTasks } from '@/composables/useGlobalTasks';
import { useToast } from '@/composables/useToast';
import { emitMockEvent, mockInvoke, resetMocks } from '../setup';

// R13: el modal pide la confirmación al diálogo unificado de la app
// (`@/composables/useToast`), ya no al `confirm` nativo de plugin-dialog.
const { unifiedConfirm } = vi.hoisted(() => ({ unifiedConfirm: vi.fn() }));
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>();
  return { ...actual, confirm: unifiedConfirm };
});

describe('DisambiguationRepairReviewModal', () => {
  beforeEach(() => {
    resetMocks();
    vi.clearAllMocks();
    const { toasts, dismiss, clearAllHistory } = useToast();
    for (const active of [...toasts.value]) dismiss(active.id);
    clearAllHistory();
  });

  // Wire payload produced by `plan_disambiguation_repair` (snake_case, like the rest of the IPC contract).
  const dryRunPlanPayload = {
    dry_run: true,
    items: [
      {
        track_id: 2507,
        isrc: 'USSM12345678',
        current_audio_path: '/Music/UPSAHL/2020 - 12345SEX/19-2000.flac',
        target_audio_path: '/Music/UPSAHL/2020 - 12345SEX/19-2000 (Remastered).flac',
        current_lrc_path: '/Music/UPSAHL/2020 - 12345SEX/19-2000.lrc',
        target_lrc_path: '/Music/UPSAHL/2020 - 12345SEX/19-2000 (Remastered).lrc',
        source_title: '19-2000 (Soulchild Remix)',
        display_title: '19-2000',
        file_disambiguator: 'Remastered',
        sha256_before: 'abc123hash',
        status: 'ready',
        baseline: {
          file_path: '/Music/UPSAHL/2020 - 12345SEX/19-2000.flac',
          input_sha256: 'abc123hash',
          input_size: 4096,
          input_modified_at: 1755000000,
        },
        applied_actions: [],
        rollback_state: null,
        errors: [],
      },
    ],
    total_candidates: 1,
    total_renamed: 0,
    total_skipped: 0,
    errors: [],
    applied_actions: [],
    rollback_state: null,
  };

  const executedPlanPayload = {
    ...dryRunPlanPayload,
    dry_run: false,
    total_renamed: 1,
    items: [
      {
        ...dryRunPlanPayload.items[0],
        status: 'repaired_success',
        output_hashes: {
          file_hash_before: 'abc123hash',
          file_hash_after: 'abc123hash',
        },
        applied_actions: ['Renamed audio file', 'Renamed LRC sidecar', 'SQLiteUpdated'],
      },
    ],
  };

  it('#885: Cancel stops the plan that is being computed, without an error', async () => {
    let rejectPlan: (reason: unknown) => void = () => {};
    const calls: string[] = [];
    mockInvoke((cmd) => {
      calls.push(cmd);
      if (cmd === 'plan_disambiguation_repair') {
        return new Promise((_resolve, reject) => { rejectPlan = reject; });
      }
      if (cmd === 'cancel_disambiguation_plan') {
        rejectPlan(new Error('Cancelled: the repair plan was stopped'));
        return null;
      }
      return null;
    });
    const wrapper = mount(DisambiguationRepairReviewModal, { global: { stubs: { teleport: true } },
      props: { modelValue: true },
    });
    await flushPromises();
    await wrapper.find('[data-testid="disambiguation-plan-cancel"]').trigger('click');
    await flushPromises();
    expect(calls).toContain('cancel_disambiguation_plan');
    // Un plan cancelado no tiene resultado: el modal se cierra, sin error ni
    // el mensaje de «no hay pistas ambiguas».
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false]);
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    expect(wrapper.text().includes('No ambiguous tracks detected')).toBe(false);
    expect(wrapper.find('[data-testid="disambiguation-plan-cancelled"]').exists()).toBe(true);
  });

  it('aborts without calling the execute command when the confirmation dialog is dismissed', async () => {
    const commands: string[] = [];
    mockInvoke((cmd) => {
      commands.push(cmd);
      if (cmd === 'plan_disambiguation_repair') return dryRunPlanPayload;
      return null;
    });
    unifiedConfirm.mockResolvedValueOnce(false);

    const wrapper = mount(DisambiguationRepairReviewModal, { global: { stubs: { teleport: true } },
      props: { modelValue: true },
    });
    await flushPromises();

    const applyButton = wrapper.findAll('button').find((b) => b.text().includes('Apply repair'));
    expect(applyButton).toBeDefined();
    await applyButton!.trigger('click');
    await flushPromises();

    expect(unifiedConfirm).toHaveBeenCalled();
    expect(commands).not.toContain('execute_disambiguation_repair');
  });

  it('executes the plan with explicit confirmation and surfaces the applied result', async () => {
    let executedArgs: Record<string, unknown> | null = null;
    let planCalls = 0;
    mockInvoke((cmd, args) => {
      if (cmd === 'plan_disambiguation_repair') {
        planCalls += 1;
        return dryRunPlanPayload;
      }
      if (cmd === 'execute_disambiguation_repair') {
        executedArgs = args ?? {};
        return executedPlanPayload;
      }
      return null;
    });
    unifiedConfirm.mockResolvedValueOnce(true);

    const wrapper = mount(DisambiguationRepairReviewModal, { global: { stubs: { teleport: true } },
      props: { modelValue: true },
    });
    await flushPromises();
    expect(planCalls).toBe(1);

    const applyButton = wrapper.findAll('button').find((b) => b.text().includes('Apply repair'));
    await applyButton!.trigger('click');
    await flushPromises();

    expect(executedArgs).not.toBeNull();
    expect((executedArgs as unknown as { confirmed: boolean }).confirmed).toBe(true);

    // The plan must reach the backend in the snake_case shape it deserializes back.
    const sentPlan = (executedArgs as unknown as { plan: Record<string, unknown> }).plan;
    expect(sentPlan.total_candidates).toBe(1);
    expect(sentPlan.items).toEqual([
      expect.objectContaining({
        track_id: 2507,
        current_audio_path: '/Music/UPSAHL/2020 - 12345SEX/19-2000.flac',
        target_audio_path: '/Music/UPSAHL/2020 - 12345SEX/19-2000 (Remastered).flac',
      }),
    ]);
    expect(Object.keys(sentPlan)).not.toContain('totalCandidates');

    const toastTitles = useToast().toasts.value.map((t) => t.title);
    expect(toastTitles.some((title) => title.includes('Repaired 1 of 1 tracks'))).toBe(true);

    // #885: applyRepair must NOT auto-call fetchPlan(), keeping applied_actions and output_hashes visible.
    expect(planCalls).toBe(1);
    expect(wrapper.text()).toContain('Renamed audio file');
    expect(wrapper.text()).toContain('SHA-256 after: abc123hash');

    // Manual Re-run plan refreshes the plan on demand.
    await wrapper.find('[data-testid="disambiguation-rerun-plan"]').trigger('click');
    await flushPromises();
    expect(planCalls).toBe(2);
  });

  it('#885: reports live plan and execution progress, disables Re-run plan during execution, and supports execution cancel', async () => {
    let resolvePlan: (value: unknown) => void = () => {};
    let resolveExec: (value: unknown) => void = () => {};
    const calls: string[] = [];

    mockInvoke((cmd) => {
      calls.push(cmd);
      if (cmd === 'plan_disambiguation_repair') {
        return new Promise((resolve) => { resolvePlan = resolve; });
      }
      if (cmd === 'execute_disambiguation_repair') {
        return new Promise((resolve) => { resolveExec = resolve; });
      }
      if (cmd === 'cancel_disambiguation_repair') {
        return null;
      }
      return null;
    });
    unifiedConfirm.mockResolvedValueOnce(true);

    const wrapper = mount(DisambiguationRepairReviewModal, {
      global: { stubs: { teleport: true } },
      props: { modelValue: true },
    });
    await flushPromises();

    // Emit live plan progress and verify both modal and useGlobalTasks update.
    emitMockEvent('disambiguation-repair-progress', {
      phase: 'plan',
      current: 2,
      total: 5,
      cancelled: false,
    });
    await flushPromises();

    expect(wrapper.find('[data-testid="disambiguation-plan-progress"]').text()).toContain('2 / 5');
    const planTask = useGlobalTasks().tasks.value.get('disambiguation-repair-plan');
    expect(planTask?.status).toBe('running');
    expect(planTask?.current).toBe(2);
    expect(planTask?.total).toBe(5);
    expect(planTask?.progress).toBe(40);

    resolvePlan(dryRunPlanPayload);
    await flushPromises();
    expect(useGlobalTasks().tasks.value.get('disambiguation-repair-plan')?.status).toBe('completed');

    // Start execution and verify Re-run plan is disabled while executing.
    const applyButton = wrapper.findAll('button').find((b) => b.text().includes('Apply repair'));
    await applyButton!.trigger('click');
    await flushPromises();

    const rerunBtn = wrapper.find('[data-testid="disambiguation-rerun-plan"]').element as HTMLButtonElement;
    expect(rerunBtn.disabled).toBe(true);

    emitMockEvent('disambiguation-repair-progress', {
      phase: 'execute',
      current: 1,
      total: 2,
      cancelled: false,
    });
    await flushPromises();

    expect(wrapper.find('[data-testid="disambiguation-execute-progress"]').text()).toContain('1 / 2');
    const execTask = useGlobalTasks().tasks.value.get('disambiguation-repair-execute');
    expect(execTask?.status).toBe('running');
    expect(execTask?.progress).toBe(50);

    // Click execution Cancel and verify cancel_disambiguation_repair is invoked.
    await wrapper.find('[data-testid="disambiguation-execute-cancel"]').trigger('click');
    await flushPromises();
    expect(calls).toContain('cancel_disambiguation_repair');

    // Resolve with partial cancelled report containing applied_actions and rollback_state.
    resolveExec({
      ...executedPlanPayload,
      cancelled: true,
      items: [
        {
          ...executedPlanPayload.items[0],
          rollback_state: 'RollbackExecuted: test note',
        },
      ],
    });
    await flushPromises();

    const rerunBtnAfter = wrapper.find('[data-testid="disambiguation-rerun-plan"]').element as HTMLButtonElement;
    expect(rerunBtnAfter.disabled).toBe(false);
    expect(wrapper.find('[data-testid="disambiguation-execute-cancelled"]').exists()).toBe(true);
    expect(wrapper.text()).toContain('Renamed audio file');
    expect(wrapper.text()).toContain('RollbackExecuted: test note');
    // X-31: a user-initiated cancel removes the task instead of marking it failed.
    expect(useGlobalTasks().tasks.value.get('disambiguation-repair-execute')).toBeUndefined();
  });

  it('surfaces backend execution failures without claiming success', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'plan_disambiguation_repair') return dryRunPlanPayload;
      if (cmd === 'execute_disambiguation_repair') throw new Error('SQLite transaction failed');
      return null;
    });
    unifiedConfirm.mockResolvedValueOnce(true);

    const wrapper = mount(DisambiguationRepairReviewModal, { global: { stubs: { teleport: true } },
      props: { modelValue: true },
    });
    await flushPromises();

    const applyButton = wrapper.findAll('button').find((b) => b.text().includes('Apply repair'));
    await applyButton!.trigger('click');
    await flushPromises();

    const toastTitles = useToast().toasts.value.map((t) => t.title);
    expect(toastTitles).toContain('Disambiguation repair failed');
    expect(toastTitles.some((title) => title.includes('Repaired'))).toBe(false);
  });
});

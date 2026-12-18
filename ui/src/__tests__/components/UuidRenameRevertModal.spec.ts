/**
 * UuidRenameRevertModal.spec.ts
 * #716: review of the files the #712 bug renamed to `NN - Title [<uuid>].ext`;
 * restoring them requires an explicit confirmation.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import UuidRenameRevertModal from '@/components/UuidRenameRevertModal.vue';
import { useToast } from '@/composables/useToast';
import { mockInvoke, resetMocks } from '../setup';

const { unifiedConfirm } = vi.hoisted(() => ({ unifiedConfirm: vi.fn() }));
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>();
  return { ...actual, confirm: unifiedConfirm };
});

const MBID = '5441c29d-3602-4898-b1a1-b77fa23b8e50';

const planPayload = {
  dry_run: true,
  items: [
    {
      track_id: 7,
      download_id: 70,
      track_title: 'Heroes',
      uuid: MBID,
      current_audio_path: `/Music/Bowie/01 - Heroes [${MBID}].flac`,
      target_audio_path: '/Music/Bowie/01 - Heroes.flac',
      current_lrc_path: `/Music/Bowie/01 - Heroes [${MBID}].lrc`,
      target_lrc_path: '/Music/Bowie/01 - Heroes.lrc',
      evidence: ['musicbrainz_id', 'file_disambiguator'],
      status: 'ready',
      baseline: null,
      applied_actions: [],
      rollback_state: null,
    },
    {
      track_id: 8,
      download_id: 80,
      track_title: 'Sky',
      uuid: MBID,
      current_audio_path: `/Music/Bowie/02 - Sky [${MBID}].flac`,
      target_audio_path: '/Music/Bowie/02 - Sky.flac',
      current_lrc_path: null,
      target_lrc_path: null,
      evidence: ['repair_history'],
      status: 'conflict_target_exists',
      baseline: null,
      applied_actions: [],
      rollback_state: null,
    },
  ],
  total_candidates: 2,
  total_ready: 1,
  total_restored: 0,
  total_skipped: 1,
  errors: [],
};

describe('UuidRenameRevertModal', () => {
  beforeEach(() => {
    resetMocks();
    vi.clearAllMocks();
    const { toasts, dismiss, clearAllHistory } = useToast();
    for (const active of [...toasts.value]) dismiss(active.id);
    clearAllHistory();
  });

  it('lists the proposed names, sibling .lrc included, and changes nothing by itself', async () => {
    const commands: string[] = [];
    mockInvoke((cmd) => {
      commands.push(cmd);
      return cmd === 'plan_uuid_rename_revert' ? planPayload : null;
    });

    const wrapper = mount(UuidRenameRevertModal, { props: { modelValue: true }, global: { stubs: { teleport: true } } });
    await flushPromises();

    const text = wrapper.text();
    expect(text).toContain('/Music/Bowie/01 - Heroes.flac');
    expect(text).toContain('/Music/Bowie/01 - Heroes.lrc');
    expect(text).toContain('Name already taken');
    expect(text).toContain('1 file ready to restore');
    expect(commands).toEqual(['plan_uuid_rename_revert']);
  });

  it('does not call the execute command when the confirmation is dismissed', async () => {
    const commands: string[] = [];
    mockInvoke((cmd) => {
      commands.push(cmd);
      return cmd === 'plan_uuid_rename_revert' ? planPayload : null;
    });
    unifiedConfirm.mockResolvedValueOnce(false);

    const wrapper = mount(UuidRenameRevertModal, { props: { modelValue: true }, global: { stubs: { teleport: true } } });
    await flushPromises();
    await wrapper.findAll('button').find((b) => b.text().includes('Restore names'))!.trigger('click');
    await flushPromises();

    expect(unifiedConfirm).toHaveBeenCalled();
    expect(commands).not.toContain('execute_uuid_rename_revert');
  });

  it('posts the reviewed plan with confirmed=true and reports the result', async () => {
    let executedArgs: Record<string, unknown> | null = null;
    mockInvoke((cmd, args) => {
      if (cmd === 'plan_uuid_rename_revert') return planPayload;
      if (cmd === 'execute_uuid_rename_revert') {
        executedArgs = args ?? {};
        return {
          ...planPayload,
          dry_run: false,
          total_restored: 1,
          items: [{ ...planPayload.items[0], status: 'restored' }, planPayload.items[1]],
        };
      }
      return null;
    });
    unifiedConfirm.mockResolvedValueOnce(true);

    const wrapper = mount(UuidRenameRevertModal, { props: { modelValue: true }, global: { stubs: { teleport: true } } });
    await flushPromises();
    await wrapper.findAll('button').find((b) => b.text().includes('Restore names'))!.trigger('click');
    await flushPromises();

    const sent = executedArgs as unknown as { confirmed: boolean; plan: Record<string, unknown> };
    expect(sent.confirmed).toBe(true);
    expect(sent.plan.total_candidates).toBe(2);
    expect(Object.keys(sent.plan)).not.toContain('totalCandidates');
    const titles = useToast().toasts.value.map((t) => t.title);
    expect(titles.some((t) => t.includes('Restored 1 of 2 files'))).toBe(true);
  });

  it('surfaces a backend failure without claiming success', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'plan_uuid_rename_revert') return planPayload;
      if (cmd === 'execute_uuid_rename_revert') throw new Error('boom');
      return null;
    });
    unifiedConfirm.mockResolvedValueOnce(true);

    const wrapper = mount(UuidRenameRevertModal, { props: { modelValue: true }, global: { stubs: { teleport: true } } });
    await flushPromises();
    await wrapper.findAll('button').find((b) => b.text().includes('Restore names'))!.trigger('click');
    await flushPromises();

    const titles = useToast().toasts.value.map((t) => t.title);
    expect(titles).toContain('Restoring the names failed');
    expect(titles.some((t) => t.startsWith('Restored'))).toBe(false);
  });
});

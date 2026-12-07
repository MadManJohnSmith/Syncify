import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    auditCatalogIdentity,
    planCatalogIdentityRepair,
    applyCatalogIdentityRepair,
    getRepairHistory,
    normalizeCatalogAuditReport,
    normalizeCatalogRepairPlan,
} from '../../api/metadata';
import type {
    CatalogIdentityAuditReport,
    CatalogRepairPlan,
} from '../../api/types';

// Mock the Tauri invokeCommand bridge
vi.mock('../../api/tauri', () => ({
    invokeCommand: vi.fn(),
}));

import { invokeCommand } from '../../api/tauri';

describe('Catalog Identity Audit & Safe Repair API (TASK-29)', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });


    describe('planCatalogIdentityRepair Contract & Safe Defaults', () => {
        it('normalizes repair plan and enforces requires_confirmation: true by default', async () => {
            const rawBackendPlan = {
                planId: 'plan-uuid-9999',
                createdAt: '2026-08-20T06:05:00Z',
                // requiresConfirmation omitted
                itemsToRepair: [
                    {
                        anomalyCategory: 'ConflictingISRC',
                        entityType: 'tracks',
                        entityId: 101,
                        currentState: "Track 101 contains invalid ISRC format: '134683067'",
                        proposedState: 'SET tracks.isrc = NULL for track 101',
                        requiresFsMutation: false,
                        filePath: null,
                    },
                ],
            };

            vi.mocked(invokeCommand).mockResolvedValueOnce(rawBackendPlan);

            const plan = await planCatalogIdentityRepair();

            expect(invokeCommand).toHaveBeenCalledWith('plan_catalog_identity_repair');
            expect(plan.plan_id).toBe('plan-uuid-9999');
            expect(plan.requires_confirmation).toBe(true);
            expect(plan.items_to_repair).toHaveLength(1);
            expect(plan.items_to_repair[0].anomaly_category).toBe('ConflictingISRC');
            expect(plan.items_to_repair[0].entity_type).toBe('tracks');
            expect(plan.items_to_repair[0].requires_fs_mutation).toBe(false);
        });
    });

    describe('applyCatalogIdentityRepair Input Validation & Guard Rails', () => {
        const validPlan: CatalogRepairPlan = {
            plan_id: 'plan-valid-1234',
            created_at: '2026-08-20T06:05:00Z',
            requires_confirmation: true,
            items_to_repair: [
                {
                    anomaly_category: 'ConflictingISRC',
                    entity_type: 'tracks',
                    entity_id: 101,
                    current_state: 'Bad ISRC',
                    proposed_state: 'Clear ISRC',
                    requires_fs_mutation: false,
                    file_path: null,
                },
            ],
        };

        it('strictly rejects execution when confirmed is false without calling IPC', async () => {
            await expect(applyCatalogIdentityRepair(validPlan, false)).rejects.toThrow(
                /execution requires explicit confirmation/i
            );
            expect(invokeCommand).not.toHaveBeenCalled();
        });

        it('strictly rejects when plan is missing, null, or has an empty plan_id', async () => {
            await expect(applyCatalogIdentityRepair(null as unknown as CatalogRepairPlan, true)).rejects.toThrow(
                /invalid repair plan/i
            );
            await expect(applyCatalogIdentityRepair({ plan_id: '' } as CatalogRepairPlan, true)).rejects.toThrow(
                /non-empty plan_id is required/i
            );
            await expect(applyCatalogIdentityRepair({ plan_id: '   ' } as CatalogRepairPlan, true)).rejects.toThrow(
                /non-empty plan_id is required/i
            );
            expect(invokeCommand).not.toHaveBeenCalled();
        });

        it('executes valid plan when confirmed is true and normalizes execution report with SHA-256 backup', async () => {
            const rawBackendExecReport = {
                planId: 'plan-valid-1234',
                executedAt: '2026-08-20T06:10:00Z',
                itemsAttempted: 1,
                itemsSucceeded: 1,
                itemsFailed: 0,
                dbBackupPath: '/tmp/syncify_backup.db',
                dbBackupSha256: 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
                errors: [],
            };

            vi.mocked(invokeCommand).mockResolvedValueOnce(rawBackendExecReport);

            const result = await applyCatalogIdentityRepair(validPlan, true);

            expect(invokeCommand).toHaveBeenCalledWith('apply_catalog_identity_repair', {
                plan: validPlan,
                confirmed: true,
            });
            expect(result.plan_id).toBe('plan-valid-1234');
            expect(result.items_succeeded).toBe(1);
            expect(result.items_failed).toBe(0);
            expect(result.db_backup_sha256).toBe('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
            expect(result.errors).toEqual([]);
        });
    });


});

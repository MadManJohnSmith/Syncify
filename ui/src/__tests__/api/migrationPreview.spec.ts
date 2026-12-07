/**
 * migrationPreview.spec.ts
 * M03b (#424): IPC wrappers for the paginated preview and the preflight.
 * The backend serializes `MigrationPreviewPage`/`MigrationPreflightReport` in
 * snake_case and the UI must never crash or fabricate counts when it omits a
 * field.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest';
import {
    cancelMigrationPreview,
    migrationPreflightReason,
    preflightMigration,
    previewMigrationPage,
} from '@/api/migration';
import { mockInvoke, resetMocks } from '../setup';

const destinations = [{ service: 'qobuz', accountId: 20 }];

describe('migration preview + preflight wrappers (M03b #424)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('keeps every preflight reason and joins them for the blocked message', async () => {
        mockInvoke(() => ({
            schema_version: 112,
            ready: false,
            schema_issues: [{ check: 'schema', message: 'migration_items.kind is missing' }],
            source_issues: [{ check: 'credentials', message: 'spotify has no stored credentials' }],
            destinations: [
                {
                    destination_service: 'qobuz',
                    destination_account_id: 20,
                    ready: false,
                    issues: [
                        { check: 'capability', message: "does not support the 'albums' collection" },
                    ],
                },
            ],
        }));

        const report = await preflightMigration('spotify', destinations);
        expect(report).not.toBeNull();
        expect(migrationPreflightReason(report!)).toBe(
            'schema: migration_items.kind is missing; credentials: spotify has no stored credentials; ' +
            "qobuz capability: does not support the 'albums' collection"
        );
    });
});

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

    it('sends the preflight request with normalized destinations and source account', async () => {
        const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            return {
                schema_version: 113,
                ready: true,
                schema_issues: [],
                source_issues: [],
                destinations: [
                    {
                        destination_service: 'qobuz',
                        destination_account_id: 20,
                        ready: true,
                        issues: [],
                    },
                ],
            };
        });

        const report = await preflightMigration(
            'spotify',
            [{ service: 'qobuz', accountId: null }],
            undefined,
            5,
            ['tracks']
        );

        expect(calls[0].cmd).toBe('preflight_migration');
        expect(calls[0].args).toMatchObject({
            sourceService: 'spotify',
            destinations: [{ service: 'qobuz', accountId: null }],
            sourceAccountId: 5,
            collections: ['tracks'],
        });
        expect((calls[0].args?.options as Record<string, unknown>).match_threshold).toBe(0.8);
        expect(report?.ready).toBe(true);
        expect(report?.schema_version).toBe(113);
        expect(report?.destinations[0].destination_account_id).toBe(20);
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

    it('returns no report when the backend does not answer with an object', async () => {
        mockInvoke(() => []);
        expect(await preflightMigration('spotify', destinations)).toBeNull();
        mockInvoke(() => null);
        expect(await preflightMigration('spotify', destinations)).toBeNull();
    });

    it('normalizes a page: cursor, items and the first-page counts by collection and destination', async () => {
        const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            return {
                items: [
                    {
                        collection: 'albums',
                        external_id: 'album-1',
                        title: 'An Album',
                        subtitle: 'An Artist',
                        playlist_id: null,
                        playlist_name: null,
                    },
                ],
                next_cursor: 'cursor-2',
                cancelled: false,
                counts: [
                    { collection: 'tracks', total: 5 },
                    { collection: 'albums', total: 2 },
                ],
                destinations: [
                    {
                        destination_service: 'qobuz',
                        destination_account_id: 20,
                        total: 7,
                        collections: [
                            {
                                collection: 'albums',
                                total: 2,
                                supported: true,
                                requested: true,
                                reason: null,
                            },
                        ],
                    },
                ],
            };
        });

        const page = await previewMigrationPage(
            'spotify',
            destinations,
            ['playlist-1'],
            ['tracks', 'albums'],
            5,
            'cursor-1',
            50,
            'preview-session'
        );

        expect(calls[0].cmd).toBe('preview_migration_page');
        expect(calls[0].args).toMatchObject({
            sourceService: 'spotify',
            destinations: [{ service: 'qobuz', accountId: 20 }],
            playlistIds: ['playlist-1'],
            collections: ['tracks', 'albums'],
            sourceAccountId: 5,
            cursor: 'cursor-1',
            limit: 50,
            previewId: 'preview-session',
        });
        expect(page.next_cursor).toBe('cursor-2');
        expect(page.cancelled).toBe(false);
        expect(page.items).toEqual([
            {
                collection: 'albums',
                external_id: 'album-1',
                title: 'An Album',
                subtitle: 'An Artist',
                playlist_id: null,
                playlist_name: null,
            },
        ]);
        expect(page.counts).toEqual([
            { collection: 'tracks', total: 5 },
            { collection: 'albums', total: 2 },
        ]);
        expect(page.destinations[0].destination_service).toBe('qobuz');
        expect(page.destinations[0].collections[0]).toMatchObject({
            collection: 'albums',
            total: 2,
            supported: true,
            requested: true,
            reason: null,
        });
    });

    it('defaults a missing page instead of fabricating items or counts', async () => {
        mockInvoke(() => null);
        const page = await previewMigrationPage('spotify', destinations);
        expect(page).toEqual({
            items: [],
            next_cursor: null,
            cancelled: false,
            counts: [],
            destinations: [],
        });
    });

    it('coerces the cancel acknowledgement to a boolean', async () => {
        mockInvoke(() => true);
        expect(await cancelMigrationPreview('preview-1')).toBe(true);
        mockInvoke(() => 'yes');
        expect(await cancelMigrationPreview('preview-1')).toBe(false);
    });
});

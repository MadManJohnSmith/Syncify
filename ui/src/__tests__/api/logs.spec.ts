/**
 * logs.spec.ts
 * Regression tests: partial log entries must never crash LogsView rendering.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { getSystemLogs, getLoggingStatus, recordSystemLog } from '@/api/logs';
import { mockInvoke, resetMocks } from '../setup';

describe('logs_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('maps unknown/aliased levels to a renderable level', async () => {
        mockInvoke((cmd) => (cmd === 'get_system_logs'
            ? [{ level: 'warning', message: 'w' }, { level: 'CRITICAL', message: 'c' }]
            : null));

        const logs = await getSystemLogs();

        expect(logs[0].level).toBe('warn');
        expect(logs[1].level).toBe('info');
    });
});

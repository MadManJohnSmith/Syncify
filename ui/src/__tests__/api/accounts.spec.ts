/**
 * accounts.spec.ts
 * Regression tests: account emails never leave the IPC boundary unmasked (ADR-0007 decision 7).
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { getAccounts } from '@/api/accounts';
import { maskEmail } from '@/api/normalize';
import { mockInvoke, resetMocks } from '../setup';

describe('accounts_mask_emails_test (ADR-0007 decision 7)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('masks an address to two local chars plus the domain, or hides it all', () => {
        expect(maskEmail('ana@spotify.com')).toBe('an•••@spotify.com');
        expect(maskEmail('jo@example.com')).toBe('j•••@example.com');
        expect(maskEmail('a@example.com')).toBe('•••@example.com');
        expect(maskEmail('  ana@spotify.com  ')).toBe('an•••@spotify.com');
        // Not shaped like an address: hide it all instead of guessing.
        expect(maskEmail('not-an-email')).toBe('•••');
        expect(maskEmail('a@b@c.com')).toBe('•••');
        expect(maskEmail('@x.com')).toBe('•••');
        expect(maskEmail('x@')).toBe('•••');
        // Absence stays absent.
        expect(maskEmail(null)).toBeNull();
        expect(maskEmail(undefined)).toBeNull();
        expect(maskEmail('')).toBeNull();
        expect(maskEmail('   ')).toBeNull();
    });

    it('masks the email of every account at the IPC boundary', async () => {
        mockInvoke(() => [
            { id: 1, service_name: 'spotify', display_name: 'John', email: 'john.doe@example.com' },
            { id: 2, service_name: 'qobuz', display_name: null, email: 'ana@qobuz.com' },
        ]);

        const accounts = await getAccounts();

        expect(accounts[0].email).toBe('jo•••@example.com');
        expect(accounts[1].email).toBe('an•••@qobuz.com');
        // The full addresses never leave this module's payload.
        const serialized = JSON.stringify(accounts);
        expect(serialized).not.toContain('john.doe@example.com');
        expect(serialized).not.toContain('ana@qobuz.com');
    });
});

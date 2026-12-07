import { describe, it, expect, beforeEach } from 'vitest';
import { usePersistedState } from '@/composables/useAsyncState';

describe('useAsyncState Composable (TASK-58)', () => {
    beforeEach(() => {
        localStorage.clear();
    });

    describe('usePersistedState', () => {
        it('handles corrupted or invalid JSON in localStorage gracefully and falls back to defaultValue', () => {
            localStorage.setItem('corrupted_key', '{invalid-json');
            expect(() => {
                const state = usePersistedState('corrupted_key', { safe: true });
                expect(state.value).toEqual({ safe: true });
            }).not.toThrow();
        });
    });
});

import { describe, it, expect, beforeEach, vi } from 'vitest';
import { nextTick } from 'vue';
import { useAsyncState, usePersistedState, debounce } from '@/composables/useAsyncState';

describe('useAsyncState Composable (TASK-58)', () => {
    beforeEach(() => {
        localStorage.clear();
        vi.clearAllMocks();
    });

    describe('usePersistedState', () => {

        it('handles corrupted or invalid JSON in localStorage gracefully and falls back to defaultValue', () => {
            localStorage.setItem('corrupted_key', '{invalid-json');
            expect(() => {
                const state = usePersistedState('corrupted_key', { safe: true });
                expect(state.value).toEqual({ safe: true });
            }).not.toThrow();
        });

        it('persists mutations to localStorage', async () => {
            const state = usePersistedState('sync_key', 'first');
            expect(state.value).toBe('first');

            state.value = 'second';
            await nextTick();

            expect(localStorage.getItem('sync_key')).toBe(JSON.stringify('second'));
        });

        it('persists deep object mutations to localStorage', async () => {
            const state = usePersistedState('deep_key', { nested: { val: 1 } });

            state.value.nested.val = 2;
            await nextTick();

            expect(JSON.parse(localStorage.getItem('deep_key')!)).toEqual({ nested: { val: 2 } });
        });
    });


});

import { vi } from 'vitest'

type PlayerApi = typeof import('../../api/player')

/**
 * Stub for `api/player`, built from the module's real exports: an export
 * added later gets its `vi.fn()` here without touching every spec that mocks
 * the module (#136 added `onPlayerPrefetchState` and broke six of them).
 *
 *   vi.mock('../../api/player', async (importOriginal) =>
 *       (await import('../mocks/playerApi')).stubPlayerApi(await importOriginal()))
 *
 * Pass `overrides` for a spec that needs a different default.
 */
export function stubPlayerApi(
    actual: PlayerApi,
    overrides: Partial<Record<keyof PlayerApi, unknown>> = {},
): PlayerApi {
    const stubs: Record<string, unknown> = {}
    for (const [name, value] of Object.entries(actual)) {
        stubs[name] = typeof value === 'function' ? vi.fn() : value
    }
    // Listeners the composable awaits and then calls as unlisten functions.
    stubs.onPlayerPrefetchState = vi.fn(() => Promise.resolve(() => {}))
    stubs.onPlayerAdvanceFailed = vi.fn(() => Promise.resolve(() => {}))
    stubs.onPlayerQueueEnded = vi.fn(() => Promise.resolve(() => {}))
    stubs.onPlayerModesChanged = vi.fn(() => Promise.resolve())
    return { ...stubs, ...overrides } as PlayerApi
}

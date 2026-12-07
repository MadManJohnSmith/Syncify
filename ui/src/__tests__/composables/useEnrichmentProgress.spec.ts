import { describe, expect, it, vi, beforeEach } from 'vitest'
import { effectScope } from 'vue'

const listeners: Array<(event: { payload: unknown }) => void> = []

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (_event: string, handler: (event: { payload: unknown }) => void) => {
    listeners.push(handler)
    return () => {
      const index = listeners.indexOf(handler)
      if (index >= 0) listeners.splice(index, 1)
    }
  }),
}))

import { useEnrichmentProgress } from '@/composables/useEnrichmentProgress'

describe('useEnrichmentProgress', () => {
  beforeEach(() => {
    listeners.length = 0
  })

  it('ignora eventos que no son del contrato', async () => {
    const scope = effectScope()
    const useProgress = scope.run(() => useEnrichmentProgress())!

    await useProgress.start()
    listeners[0]({ payload: { kind: 'lastfm_genre', current: 99 } })

    expect(useProgress.progress.value?.total).toBe(0)
    scope.stop()
  })
})

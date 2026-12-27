import { describe, it, expect, beforeEach } from 'vitest'
import { nextTick } from 'vue'
import { useLiveAnnouncer, resetLiveAnnouncer } from '@/composables/useLiveAnnouncer'

describe('useLiveAnnouncer', () => {
  beforeEach(() => {
    resetLiveAnnouncer()
  })

  it('announces polite and assertive messages in separate regions', () => {
    const { politeMessage, assertiveMessage, announcePolite, announceAssertive } = useLiveAnnouncer()

    announcePolite('Library scan complete')
    expect(politeMessage.value).toBe('Library scan complete')
    expect(assertiveMessage.value).toBe('')

    announceAssertive('Failed to connect to provider')
    expect(assertiveMessage.value).toBe('Failed to connect to provider')
    expect(politeMessage.value).toBe('Library scan complete')
  })

  it('re-triggers repeated identical announcements across a tick', async () => {
    const { assertiveMessage, announceAssertive } = useLiveAnnouncer()

    announceAssertive('Path is required')
    expect(assertiveMessage.value).toBe('Path is required')

    announceAssertive('Path is required')
    expect(assertiveMessage.value).toBe('')

    await nextTick()
    expect(assertiveMessage.value).toBe('Path is required')
  })

  it('throttles high-frequency progress updates to coarse milestones and announces 100% immediately', () => {
    const { politeMessage, announceProgress, clearProgressKey } = useLiveAnnouncer()

    // Sub-milestone ticks stay silent
    expect(announceProgress('sync', 5, 'Sync 5%')).toBe(false)
    expect(announceProgress('sync', 18, 'Sync 18%')).toBe(false)
    expect(politeMessage.value).toBe('')

    // 25% milestone announces once
    expect(announceProgress('sync', 25, 'Sync 25%')).toBe(true)
    expect(politeMessage.value).toBe('Sync 25%')
    expect(announceProgress('sync', 30, 'Sync 30%')).toBe(false)
    expect(announceProgress('sync', 49, 'Sync 49%')).toBe(false)
    expect(politeMessage.value).toBe('Sync 25%')

    // 50% milestone announces
    expect(announceProgress('sync', 50, 'Sync 50%')).toBe(true)
    expect(politeMessage.value).toBe('Sync 50%')

    // Completion (100%) announces immediately even if 75% was skipped
    expect(announceProgress('sync', 100, 'Sync 100%')).toBe(true)
    expect(politeMessage.value).toBe('Sync 100%')

    // Duplicate 100% does not repeat until key is cleared
    expect(announceProgress('sync', 100, 'Sync 100%')).toBe(false)

    clearProgressKey('sync')
    expect(announceProgress('sync', 25, 'Sync restarted 25%')).toBe(true)
    expect(politeMessage.value).toBe('Sync restarted 25%')
  })
})

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import MusicBrainzMatchModal from '@/components/MusicBrainzMatchModal.vue'
import { mockInvoke, resetMocks } from '../setup'

interface Deferred<T> {
  promise: Promise<T>
  resolve: (value: T) => void
  reject: (reason?: unknown) => void
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

const sampleTrack = {
  id: 42,
  title: 'Midnight City (Rip)',
  artist: 'M83',
  album: 'Unknown Album',
  year: 2011,
}

const sampleMatches = [
  {
    recording_id: 'rec-1',
    title: 'Midnight City',
    artist: 'M83',
    album: "Hurry Up, We're Dreaming",
    release_date: '2011-10-18',
    score: 98,
    source: 'musicbrainz',
  },
  {
    recording_id: 'rec-2',
    title: 'Midnight City - Radio Edit',
    artist: 'M83',
    album: "Hurry Up, We're Dreaming",
    release_date: '2011-10-18',
    score: 92,
    source: 'musicbrainz',
  },
]

function getDialog(): HTMLElement {
  const dialog = document.body.querySelector('[role="dialog"]') as HTMLElement | null
  expect(dialog).not.toBeNull()
  return dialog!
}

function findButtonByText(root: ParentNode, label: string): HTMLButtonElement | undefined {
  return Array.from(root.querySelectorAll('button')).find(
    (btn) => btn.textContent?.trim().includes(label),
  ) as HTMLButtonElement | undefined
}

describe('MusicBrainzMatchModal state feedback', () => {
  beforeEach(() => {
    resetMocks()
  })

  afterEach(() => {
    vi.restoreAllMocks()
    document.body.innerHTML = ''
  })

  it('shows SkeletonRows and searching heading while pending and never flashes No matches found', async () => {
    const pending = createDeferred<typeof sampleMatches>()
    mockInvoke((cmd) => {
      if (cmd === 'match_musicbrainz') return pending.promise
      return undefined
    })

    const wrapper = mount(MusicBrainzMatchModal, {
      attachTo: document.body,
      props: { modelValue: true, track: sampleTrack },
    })
    await nextTick()

    const dialog = getDialog()
    expect(dialog.querySelector('.skeleton.is-rows')).not.toBeNull()
    expect(dialog.textContent).toContain('Searching MusicBrainz...')
    expect(dialog.textContent).not.toContain('No matches found')
    expect(dialog.textContent).not.toContain('Found 0 matches')

    pending.resolve(sampleMatches)
    await flushPromises()
    await nextTick()

    expect(dialog.querySelector('.skeleton.is-rows')).toBeNull()
    expect(dialog.textContent).toContain('Found 2 matches')
    expect(dialog.textContent).toContain('Midnight City')

    wrapper.unmount()
  })

  it('renders block ErrorMessage on search failure with expandable details, Retry Search, and Clear Album Filter', async () => {
    const consoleSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    let attempt = 0
    const receivedParams: Array<Record<string, unknown>> = []

    mockInvoke((cmd, args) => {
      if (cmd === 'match_musicbrainz') {
        attempt += 1
        receivedParams.push((args?.params ?? {}) as Record<string, unknown>)
        if (attempt === 1) {
          return Promise.reject(
            new Error('match_musicbrainz: MusicBrainz rate limit exceeded\nstack backtrace:\n  0: syncify::mb'),
          )
        }
        return Promise.resolve(sampleMatches)
      }
      return undefined
    })

    const wrapper = mount(MusicBrainzMatchModal, {
      attachTo: document.body,
      props: { modelValue: true, track: sampleTrack },
    })
    await flushPromises()
    await nextTick()

    const dialog = getDialog()
    const errorEl = dialog.querySelector('.error-message.is-block') as HTMLElement | null
    expect(errorEl).not.toBeNull()
    expect(errorEl?.getAttribute('role')).toBe('alert')
    expect(errorEl?.textContent).toContain('Could not search MusicBrainz')
    expect(errorEl?.textContent).toContain('MusicBrainz rate limit exceeded')
    // Primary message must not leak stack traces or Rust command name
    const primaryText = errorEl?.querySelector('.error-text')?.textContent ?? ''
    expect(primaryText).not.toContain('stack backtrace')
    expect(primaryText).not.toContain('match_musicbrainz')
    expect(dialog.textContent).not.toContain('No matches found')
    expect(dialog.textContent).not.toContain('Found 0 matches')

    // Raw details are behind "Show details"
    expect(errorEl?.querySelector('.error-detail')).toBeNull()
    const showDetailsBtn = findButtonByText(errorEl!, 'Show details')
    expect(showDetailsBtn).toBeDefined()
    showDetailsBtn!.click()
    await nextTick()
    expect(errorEl?.querySelector('.error-detail')?.textContent).toContain('stack backtrace')

    // Secondary Clear Album Filter action is visible because track has an album
    const clearAlbumBtn = dialog.querySelector('[data-testid="mb-clear-album-filter"]') as HTMLButtonElement | null
    expect(clearAlbumBtn).not.toBeNull()
    expect(clearAlbumBtn?.textContent).toContain('Clear Album Filter')

    // Retry Search triggers a fresh lookup and clears error state
    const retryBtn = dialog.querySelector('[data-testid="mb-retry-search"]') as HTMLButtonElement | null
    expect(retryBtn).not.toBeNull()
    retryBtn!.click()
    await flushPromises()
    await nextTick()

    expect(attempt).toBe(2)
    expect(dialog.querySelector('.error-message')).toBeNull()
    expect(dialog.textContent).toContain('Found 2 matches')

    // Also verify Clear Album Filter clears the album input and re-searches without album
    attempt = 0
    await wrapper.setProps({ modelValue: false })
    await nextTick()
    await wrapper.setProps({ modelValue: true })
    await flushPromises()
    await nextTick()

    const reopenedDialog = getDialog()
    const clearBtnAfterReopen = reopenedDialog.querySelector('[data-testid="mb-clear-album-filter"]') as HTMLButtonElement
    clearBtnAfterReopen.click()
    await flushPromises()
    await nextTick()

    expect(receivedParams[receivedParams.length - 1]?.album).toBeUndefined()
    expect(reopenedDialog.textContent).toContain('Found 2 matches')
    expect(consoleSpy).toHaveBeenCalled()

    wrapper.unmount()
  })

  it('renders EmptyState only after a successful empty search and offers Clear Album Filter when album is non-empty', async () => {
    const receivedParams: Array<Record<string, unknown>> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'match_musicbrainz') {
        const params = (args?.params ?? {}) as Record<string, unknown>
        receivedParams.push(params)
        return params.album ? [] : sampleMatches
      }
      return undefined
    })

    const wrapper = mount(MusicBrainzMatchModal, {
      attachTo: document.body,
      props: { modelValue: true, track: sampleTrack },
    })
    await flushPromises()
    await nextTick()

    const dialog = getDialog()
    expect(dialog.textContent).toContain('No matches found')
    expect(dialog.textContent).not.toContain('Found 0 matches')

    const clearAlbumBtn = findButtonByText(dialog, 'Clear Album Filter')
    expect(clearAlbumBtn).toBeDefined()
    clearAlbumBtn!.click()
    await flushPromises()
    await nextTick()

    expect(receivedParams).toHaveLength(2)
    expect(receivedParams[1]?.album).toBeUndefined()
    expect(dialog.textContent).toContain('Found 2 matches')

    wrapper.unmount()
  })

  it('ignores stale responses from an earlier pending search request', async () => {
    const first = createDeferred<typeof sampleMatches>()
    const second = createDeferred<typeof sampleMatches>()
    let callCount = 0

    mockInvoke((cmd) => {
      if (cmd === 'match_musicbrainz') {
        callCount += 1
        return callCount === 1 ? first.promise : second.promise
      }
      return undefined
    })

    const wrapper = mount(MusicBrainzMatchModal, {
      attachTo: document.body,
      props: { modelValue: true, track: sampleTrack },
    })
    await nextTick()
    expect(callCount).toBe(1)

    // Trigger a second search via Enter while the first is still pending
    const titleInput = document.body.querySelector('#mb-title') as HTMLInputElement
    titleInput.value = 'Midnight City Remix'
    titleInput.dispatchEvent(new Event('input'))
    titleInput.dispatchEvent(new KeyboardEvent('keyup', { key: 'Enter', bubbles: true }))
    await nextTick()
    expect(callCount).toBe(2)

    // Resolve the second (newer) request first
    second.resolve([sampleMatches[1]])
    await flushPromises()
    await nextTick()

    const dialog = getDialog()
    expect(dialog.textContent).toContain('Found 1 matches')
    expect(dialog.textContent).toContain('Midnight City - Radio Edit')

    // Late resolution of the first (stale) request must be ignored
    first.resolve(sampleMatches)
    await flushPromises()
    await nextTick()

    expect(dialog.textContent).toContain('Found 1 matches')
    expect(dialog.textContent).not.toContain('Found 2 matches')

    wrapper.unmount()
  })

  it('shows card ErrorMessage and preserves selected match highlight when apply rejects or returns false, and retries on click', async () => {
    const consoleSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    let applyAttempt = 0

    mockInvoke((cmd) => {
      if (cmd === 'match_musicbrainz') return sampleMatches
      if (cmd === 'apply_musicbrainz_match') {
        applyAttempt += 1
        if (applyAttempt === 1) {
          return Promise.reject(new Error('SQLITE_BUSY: database is locked'))
        }
        if (applyAttempt === 2) {
          return Promise.resolve(false)
        }
        return Promise.resolve(true)
      }
      if (cmd === 'get_library_track_detail') {
        return { track: { ...sampleTrack, title: 'Midnight City' } }
      }
      return undefined
    })

    const wrapper = mount(MusicBrainzMatchModal, {
      attachTo: document.body,
      props: { modelValue: true, track: sampleTrack },
    })
    await flushPromises()
    await nextTick()

    const dialog = getDialog()
    const applyButtons = Array.from(dialog.querySelectorAll('button')).filter(
      (b) => b.textContent?.trim() === 'Apply Match',
    ) as HTMLButtonElement[]
    expect(applyButtons).toHaveLength(2)

    // First apply rejects -> modal stays open, card highlighted, error card shown
    applyButtons[0].click()
    await flushPromises()
    await nextTick()

    expect(wrapper.emitted('update:modelValue')).toBeUndefined()
    expect(wrapper.emitted('saved')).toBeUndefined()
    const applyErrorCard = dialog.querySelector('.error-message.is-card') as HTMLElement | null
    expect(applyErrorCard).not.toBeNull()
    expect(applyErrorCard?.textContent).toContain('Could not apply match')
    expect(applyErrorCard?.textContent).toContain('SQLITE_BUSY: database is locked')
    expect(dialog.querySelectorAll('.ring-2.ring-accent')).toHaveLength(1)

    // Retry Apply -> second attempt returns false -> still open with card error
    const retryApplyBtn = dialog.querySelector('[data-testid="mb-retry-apply"]') as HTMLButtonElement
    retryApplyBtn.click()
    await flushPromises()
    await nextTick()

    expect(applyAttempt).toBe(2)
    expect(wrapper.emitted('update:modelValue')).toBeUndefined()
    expect(dialog.querySelector('.error-message.is-card')).not.toBeNull()
    expect(dialog.querySelectorAll('.ring-2.ring-accent')).toHaveLength(1)

    // Retry Apply again -> third attempt succeeds -> emits saved & closes modal
    const retryApplyBtn2 = dialog.querySelector('[data-testid="mb-retry-apply"]') as HTMLButtonElement
    retryApplyBtn2.click()
    await flushPromises()
    await nextTick()

    expect(applyAttempt).toBe(3)
    expect(wrapper.emitted('saved')).toHaveLength(1)
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])
    expect(consoleSpy).toHaveBeenCalled()

    wrapper.unmount()
  })

  it('clears search and apply error states on modal close and reopen', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    let failApply = true

    mockInvoke((cmd) => {
      if (cmd === 'match_musicbrainz') return sampleMatches
      if (cmd === 'apply_musicbrainz_match') {
        if (failApply) return Promise.reject(new Error('Disk I/O error'))
        return Promise.resolve(true)
      }
      return undefined
    })

    const wrapper = mount(MusicBrainzMatchModal, {
      attachTo: document.body,
      props: { modelValue: true, track: sampleTrack },
    })
    await flushPromises()
    await nextTick()

    const dialog = getDialog()
    const applyBtn = findButtonByText(dialog, 'Apply Match')!
    applyBtn.click()
    await flushPromises()
    await nextTick()
    expect(dialog.querySelector('.error-message.is-card')).not.toBeNull()

    // Close and reopen modal
    failApply = false
    await wrapper.setProps({ modelValue: false })
    await nextTick()
    await wrapper.setProps({ modelValue: true })
    await flushPromises()
    await nextTick()

    expect(getDialog().querySelector('.error-message')).toBeNull()
    expect(getDialog().querySelectorAll('.ring-2.ring-accent')).toHaveLength(0)

    wrapper.unmount()
  })
})

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import CommandPalette from '@/components/CommandPalette.vue'
import KeyboardShortcuts from '@/components/KeyboardShortcuts.vue'
import StatusBar from '@/components/StatusBar.vue'
import { ALL_NAV_ITEMS } from '@/components/shell/navigation'
import { SETTINGS_CATEGORIES } from '@/views/settings/settingsCategories'
import { useGlobalTasks, resetGlobalTasks } from '@/composables/useGlobalTasks'
import { PALETTE_TASK_IDS } from '@/composables/usePaletteCommandRunner'
import { useToast } from '@/composables/useToast'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { closeShortcutsHelp, openShortcutsHelp } from '@/composables/useKeyboardShortcuts'
import * as libraryApi from '@/api/library'
import * as accountsApi from '@/api/accounts'
import * as lyricsApi from '@/api/lyrics'
import * as downloadEnqueue from '@/api/downloadEnqueue'

const push = vi.fn()

vi.mock('vue-router', async (importOriginal) => {
  const actual = await importOriginal<typeof import('vue-router')>()
  return {
    ...actual,
    useRouter: () => ({ push, currentRoute: { value: { path: '/dashboard' } } }),
  }
})

vi.mock('@/api/library', () => ({
  searchTracks: vi.fn(),
  getFavoriteTracks: vi.fn(),
  getLibrary: vi.fn(),
  exportLibrary: vi.fn(),
}))

vi.mock('@/api/accounts', () => ({
  getServiceStatuses: vi.fn(),
  syncService: vi.fn(),
}))

vi.mock('@/api/lyrics', () => ({
  batchFetchLyricsWithProgress: vi.fn(),
  cancelBatchFetchLyrics: vi.fn(),
  newBatchRunId: vi.fn(() => 9001),
}))

vi.mock('@/api/downloadEnqueue', () => ({
  enqueueDownloads: vi.fn(),
  enqueueRefusal: vi.fn(() => null),
}))

async function openPaletteWith(query: string) {
  const wrapper = mount(CommandPalette, { attachTo: document.body })
  wrapper.vm.open()
  await flushPromises()

  const input = document.body.querySelector('.palette-input input') as HTMLInputElement
  input.value = query
  input.dispatchEvent(new Event('input'))
  await vi.advanceTimersByTimeAsync(250)
  await flushPromises()
  return wrapper
}

function clearToasts() {
  const { toasts, dismiss, clearAllHistory } = useToast()
  toasts.value.forEach((t) => dismiss(t.id))
  clearAllHistory()
}

describe('Unified registries & tracked CommandPalette tasks', () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true })
    resetGlobalTasks()
    useEventBus().offAll()
    closeShortcutsHelp()
    clearToasts()
    push.mockReset()
    localStorage.clear()
    vi.mocked(libraryApi.searchTracks).mockResolvedValue({
      tracks: [], total: 0, offset: 0, limit: 10, has_more: false,
    } as unknown as Awaited<ReturnType<typeof libraryApi.searchTracks>>)
    vi.mocked(accountsApi.getServiceStatuses).mockResolvedValue([])
  })

  afterEach(async () => {
    await vi.advanceTimersByTimeAsync(500)
    vi.useRealTimers()
    resetGlobalTasks()
    useEventBus().offAll()
    closeShortcutsHelp()
    clearToasts()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  describe('Navigation & keyboard shortcut parity', () => {
    it('exposes all 12 canonical views in CommandPalette and navigates to their exact routes', async () => {
      expect(ALL_NAV_ITEMS).toHaveLength(12)

      for (const item of ALL_NAV_ITEMS) {
        push.mockReset()
        const wrapper = await openPaletteWith(item.label)
        const navRows = Array.from(document.body.querySelectorAll('.result-nav'))
        const match = navRows.find((el) => el.textContent?.includes(`Go to ${item.label}`)) as HTMLElement | undefined
        expect(match, `Expected CommandPalette to include "${item.label}"`).toBeDefined()
        expect(match!.querySelector('kbd')?.textContent?.trim()).toBe(item.shortcut)
        match!.click()
        await flushPromises()
        expect(push).toHaveBeenCalledWith(item.to)
        wrapper.unmount()
      }
    })

    it('matches KeyboardShortcuts bindings with CommandPalette and has zero duplicate /downloads or /queue routes', async () => {
      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          { path: '/', redirect: '/dashboard' },
          ...ALL_NAV_ITEMS.map((item) => ({ path: item.to, component: { template: '<div/>' } })),
        ],
      })

      const wrapper = mount(KeyboardShortcuts, {
        attachTo: document.body,
        global: { plugins: [router] },
      })
      openShortcutsHelp()
      await flushPromises()

      const sections = Array.from(document.body.querySelectorAll('.shortcut-section'))
      const navSection = sections.find((s) => s.querySelector('h3')?.textContent?.trim() === 'Navigation')
      expect(navSection).toBeDefined()

      const navRows = Array.from(navSection!.querySelectorAll('.shortcut-row')).map((row) => ({
        action: row.querySelector('span')?.textContent?.trim() || '',
        combo: Array.from(row.querySelectorAll('kbd')).map((k) => k.textContent?.trim()).join('+'),
      }))

      expect(navRows).toHaveLength(ALL_NAV_ITEMS.length)
      expect(navRows.filter((r) => r.action.includes('Downloads'))).toHaveLength(1)
      expect(navRows.some((r) => r.action.includes('Queue'))).toBe(false)

      for (const item of ALL_NAV_ITEMS) {
        const expected = navRows.find((r) => r.action === `Go to ${item.label}`)
        expect(expected, `Missing "${item.label}" in KeyboardShortcuts`).toBeDefined()
        expect(expected!.combo).toBe(item.shortcut)
      }

      wrapper.unmount()
    })
  })

  describe('Settings tab parity', () => {
    it('lists all 12 canonical SettingsView tabs on ">" with matching labels and navigates to ?tab=<id>', async () => {
      expect(SETTINGS_CATEGORIES).toHaveLength(12)

      const wrapper = await openPaletteWith('>')
      const settingRows = Array.from(document.body.querySelectorAll('.result-setting'))
      expect(settingRows).toHaveLength(SETTINGS_CATEGORIES.length)

      const titles = settingRows.map((el) => el.querySelector('p.text-sm')?.textContent?.trim())
      expect(titles).toEqual(SETTINGS_CATEGORIES.map((c) => c.name))

      // Clicking "Backup & Restore" opens ?tab=backup
      const backupIdx = SETTINGS_CATEGORIES.findIndex((c) => c.id === 'backup')
      ;(settingRows[backupIdx] as HTMLElement).click()
      await flushPromises()
      expect(push).toHaveBeenCalledWith({ path: '/settings', query: { tab: 'backup' } })

      wrapper.unmount()
    })

    it('matches settings tabs via searchable keywords', async () => {
      const wrapper = await openPaletteWith('>replaygain')
      const settingRows = Array.from(document.body.querySelectorAll('.result-setting'))
      expect(settingRows.length).toBeGreaterThan(0)
      expect(settingRows[0].textContent).toContain('Audio Processing')
      wrapper.unmount()
    })

    it('navigates directly to Scrobbling when searching scrobble, Last.fm, or ListenBrainz', async () => {
      for (const query of ['>scrobble', '>Last.fm', '>ListenBrainz']) {
        push.mockClear()
        const wrapper = await openPaletteWith(query)
        const settingRows = Array.from(document.body.querySelectorAll('.result-setting'))
        expect(settingRows.length).toBeGreaterThan(0)
        expect(settingRows[0].textContent).toContain('Scrobbling')
        ;(settingRows[0] as HTMLElement).click()
        await flushPromises()
        expect(push).toHaveBeenCalledWith({ path: '/settings', query: { tab: 'scrobbling' } })
        wrapper.unmount()
      }
    })
  })

  describe('Dynamic service sync listing', () => {
    it('lists sync commands only for connected services formatted with formatServiceName', async () => {
      vi.mocked(accountsApi.getServiceStatuses).mockResolvedValue([
        { name: 'spotify', connected: false, account_email: null, library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
        { name: 'qobuz', connected: true, account_email: 'a@b.c', library_count: 10, favorites_count: 2, playlists_count: 1, last_synced: null, credentials_invalid: false },
        { name: 'tidal', connected: true, account_email: 'a@b.c', library_count: 5, favorites_count: 1, playlists_count: 0, last_synced: null, credentials_invalid: false },
        { name: 'deezer', connected: true, account_email: 'a@b.c', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
        { name: 'soundcloud', connected: true, account_email: 'a@b.c', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
        { name: 'apple_music', connected: true, account_email: 'a@b.c', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
      ])

      const wrapper = await openPaletteWith('/sync')
      const actionNames = Array.from(document.body.querySelectorAll('.result-action p.text-sm')).map(
        (el) => el.textContent?.trim(),
      )

      expect(actionNames).toEqual([
        'Sync Qobuz',
        'Sync Tidal',
        'Sync Deezer',
        'Sync SoundCloud',
        'Sync Apple Music',
      ])
      expect(actionNames).not.toContain('Sync Spotify')
      wrapper.unmount()
    })
  })

  describe('Tracked global tasks, duplicate-run guards, and cancellation', () => {
    it('tracks per-service sync in useGlobalTasks before awaiting syncService and blocks duplicates', async () => {
      vi.mocked(accountsApi.getServiceStatuses).mockResolvedValue([
        { name: 'qobuz', connected: true, account_email: 'a@b.c', library_count: 10, favorites_count: 2, playlists_count: 1, last_synced: null, credentials_invalid: false },
      ])

      type SyncResult = Awaited<ReturnType<typeof accountsApi.syncService>>
      let resolveSync!: (value: SyncResult) => void
      vi.mocked(accountsApi.syncService).mockImplementation(
        () => new Promise<SyncResult>((resolve) => { resolveSync = resolve }),
      )

      const wrapper = await openPaletteWith('/sync qobuz')
      ;(document.body.querySelector('.result-action') as HTMLElement).click()
      await flushPromises()

      const { tasks } = useGlobalTasks()
      expect(tasks.value.get('sync-qobuz')?.status).toBe('running')
      expect(useToast().toasts.value.some((t) => t.type === 'info' && t.title.includes('Syncing Qobuz'))).toBe(true)

      // Triggering a second concurrent run is blocked
      wrapper.vm.open()
      await flushPromises()
      const input = document.body.querySelector('.palette-input input') as HTMLInputElement
      input.value = '/sync qobuz'
      input.dispatchEvent(new Event('input'))
      await vi.advanceTimersByTimeAsync(250)
      await flushPromises()
      ;(document.body.querySelector('.result-action') as HTMLElement).click()
      await flushPromises()

      expect(accountsApi.syncService).toHaveBeenCalledTimes(1)
      expect(useToast().toasts.value.some((t) => t.title.includes('already in progress'))).toBe(true)

      resolveSync({ success: true, imported_tracks_total: 4, message: 'ok' } as unknown as SyncResult)
      await flushPromises()
      expect(tasks.value.get('sync-qobuz')?.status).toBe('completed')

      wrapper.unmount()
    })

    it('cancels Download all favorites cleanly between pagination pages', async () => {
      type FavoritesPage = Awaited<ReturnType<typeof libraryApi.getFavoriteTracks>>
      let resolveFirstPage!: (value: FavoritesPage) => void
      vi.mocked(libraryApi.getFavoriteTracks).mockImplementationOnce(
        () => new Promise<FavoritesPage>((resolve) => { resolveFirstPage = resolve }),
      )

      const wrapper = await openPaletteWith('/Download all favorites')
      ;(document.body.querySelector('.result-action') as HTMLElement).click()
      await flushPromises()

      const { tasks, cancelTask } = useGlobalTasks()
      const task = tasks.value.get(PALETTE_TASK_IDS.downloadFavorites)
      expect(task?.status).toBe('running')
      expect(task?.cancellable).toBe(true)

      await cancelTask(PALETTE_TASK_IDS.downloadFavorites)
      resolveFirstPage({ tracks: [{ id: 1 }], total: 400, offset: 0, limit: 200, has_more: true } as unknown as FavoritesPage)
      await flushPromises()

      expect(libraryApi.getFavoriteTracks).toHaveBeenCalledTimes(1)
      expect(downloadEnqueue.enqueueDownloads).not.toHaveBeenCalled()
      expect(tasks.value.has(PALETTE_TASK_IDS.downloadFavorites)).toBe(false)

      wrapper.unmount()
    })

    it('tracks batch lyrics with newBatchRunId, updates progress, and calls cancelBatchFetchLyrics on cancel', async () => {
      vi.mocked(libraryApi.getLibrary).mockResolvedValueOnce({
        tracks: [
          { id: 10, title: 'A', lyrics_type: 'none' },
          { id: 11, title: 'B', lyrics_type: 'synced' },
          { id: 12, title: 'C', lyrics_type: null },
        ],
        total: 3,
        offset: 0,
        limit: 200,
        has_more: false,
      } as unknown as Awaited<ReturnType<typeof libraryApi.getLibrary>>)

      type BatchLyricsResult = Awaited<ReturnType<typeof lyricsApi.batchFetchLyricsWithProgress>>
      let resolveBatch!: (value: BatchLyricsResult) => void
      vi.mocked(lyricsApi.batchFetchLyricsWithProgress).mockImplementationOnce(
        () => new Promise<BatchLyricsResult>((resolve) => { resolveBatch = resolve }),
      )
      vi.mocked(lyricsApi.cancelBatchFetchLyrics).mockResolvedValue(true)

      const wrapper = await openPaletteWith('/Fetch lyrics for all tracks')
      ;(document.body.querySelector('.result-action') as HTMLElement).click()
      await flushPromises()

      expect(lyricsApi.newBatchRunId).toHaveBeenCalledTimes(1)
      expect(lyricsApi.batchFetchLyricsWithProgress).toHaveBeenCalledWith([10, 12], 9001)

      const { tasks, cancelTask } = useGlobalTasks()
      expect(tasks.value.get(PALETTE_TASK_IDS.fetchLyrics)?.status).toBe('running')
      expect(tasks.value.get(PALETTE_TASK_IDS.fetchLyrics)?.cancellable).toBe(true)

      await useEventBus().emit(TauriEvents.LYRICS_FETCH_PROGRESS, {
        status: 'found',
        current: 1,
        total: 2,
        track: 'Artist - A',
      })
      await flushPromises()
      expect(tasks.value.get(PALETTE_TASK_IDS.fetchLyrics)?.progress).toBe(50)

      await cancelTask(PALETTE_TASK_IDS.fetchLyrics)
      expect(lyricsApi.cancelBatchFetchLyrics).toHaveBeenCalledWith(9001)

      resolveBatch({ fetched: 1, failed: 0, skipped: 0, cancelled: true } as unknown as BatchLyricsResult)
      await flushPromises()
      expect(tasks.value.has(PALETTE_TASK_IDS.fetchLyrics)).toBe(false)

      wrapper.unmount()
    })

    it('tracks Export library in useGlobalTasks and prevents duplicate runs', async () => {
      type ExportResult = Awaited<ReturnType<typeof libraryApi.exportLibrary>>
      let resolveExport!: (value: ExportResult) => void
      vi.mocked(libraryApi.exportLibrary).mockImplementationOnce(
        () => new Promise<ExportResult>((resolve) => { resolveExport = resolve }),
      )

      const wrapper = await openPaletteWith('/Export library')
      ;(document.body.querySelector('.result-action') as HTMLElement).click()
      await flushPromises()

      const { tasks } = useGlobalTasks()
      expect(tasks.value.get(PALETTE_TASK_IDS.exportLibrary)?.status).toBe('running')

      // Duplicate attempt is blocked
      wrapper.vm.open()
      await flushPromises()
      const input = document.body.querySelector('.palette-input input') as HTMLInputElement
      input.value = '/Export library'
      input.dispatchEvent(new Event('input'))
      await vi.advanceTimersByTimeAsync(250)
      await flushPromises()
      ;(document.body.querySelector('.result-action') as HTMLElement).click()
      await flushPromises()
      expect(libraryApi.exportLibrary).toHaveBeenCalledTimes(1)

      resolveExport({ tracks_count: 42, file_path: '/tmp/library.json' } as unknown as ExportResult)
      await flushPromises()
      expect(tasks.value.get(PALETTE_TASK_IDS.exportLibrary)?.status).toBe('completed')

      wrapper.unmount()
    })

    it('renders a Cancel button in StatusBar Background Processes for cancellable tasks', async () => {
      const onCancel = vi.fn()
      const { addTask } = useGlobalTasks()
      addTask(
        {
          id: PALETTE_TASK_IDS.fetchLyrics,
          type: 'lyrics',
          name: 'Fetching missing lyrics',
          status: 'running',
          progress: 25,
          current: 5,
          total: 20,
        },
        { onCancel },
      )

      const bar = mount(StatusBar, { attachTo: document.body })
      await flushPromises()
      await bar.find('.sync-status').trigger('click')
      await flushPromises()

      const cancelBtn = bar.find(`[data-testid="cancel-task-${PALETTE_TASK_IDS.fetchLyrics}"]`)
      expect(cancelBtn.exists()).toBe(true)
      await cancelBtn.trigger('click')
      await flushPromises()

      expect(onCancel).toHaveBeenCalledTimes(1)
      bar.unmount()
    })
  })
})

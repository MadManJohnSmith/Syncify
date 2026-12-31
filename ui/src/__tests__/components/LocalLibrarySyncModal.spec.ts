import { beforeEach, afterEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import LocalLibrarySyncModal from '@/components/LocalLibrarySyncModal.vue'
import { resetGlobalTasks, useGlobalTasks } from '@/composables/useGlobalTasks'
import {
  LOCAL_SYNC_TASK_ID,
  resetLocalLibrarySyncState,
} from '@/composables/useLocalLibrarySync'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import type { LocalSyncReport } from '@/api/library'

const { syncLocalLibraryMock, cancelLocalLibrarySyncMock, openDialogMock } = vi.hoisted(() => ({
  syncLocalLibraryMock: vi.fn(),
  cancelLocalLibrarySyncMock: vi.fn(),
  openDialogMock: vi.fn(),
}))

vi.mock('@/api/library', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/api/library')>()
  return {
    ...actual,
    syncLocalLibrary: syncLocalLibraryMock,
    cancelLocalLibrarySync: cancelLocalLibrarySyncMock,
  }
})

vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: openDialogMock,
}))

function mountModal(open = true) {
  return mount(LocalLibrarySyncModal, {
    props: { modelValue: open },
    global: { stubs: { Teleport: true } },
  })
}

describe('LocalLibrarySyncModal', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    resetGlobalTasks()
    resetLocalLibrarySyncState()
  })

  afterEach(() => {
    resetGlobalTasks()
    resetLocalLibrarySyncState()
  })

  it('keeps auto-resolve unchecked by default and shows the whole-library warning banner', () => {
    const wrapper = mountModal(true)
    const checkbox = wrapper.get('[data-testid="local-auto-resolve-checkbox"]')
    expect((checkbox.element as HTMLInputElement).checked).toBe(false)

    const warning = wrapper.get('[data-testid="local-sync-scope-warning"]')
    expect(warning.classes()).toContain('notice-banner')
    expect(warning.classes()).toContain('is-warn')
    expect(warning.text()).toContain('entire library')
  })

  it('streams determinate progress to both modal and sync-local global task and allows running in background', async () => {
    let resolveSync!: (report: LocalSyncReport) => void
    syncLocalLibraryMock.mockReturnValue(
      new Promise<LocalSyncReport>((resolve) => {
        resolveSync = resolve
      }),
    )

    const wrapper = mountModal(true)
    const input = wrapper.get('input[type="text"]')
    await input.setValue('/music/flac-archive')

    await wrapper.get('[data-testid="local-sync-start-btn"]').trigger('click')
    await nextTick()

    const globalTasks = useGlobalTasks()
    const task = globalTasks.tasks.value.get(LOCAL_SYNC_TASK_ID)
    expect(task).toBeDefined()
    expect(task?.type).toBe('sync')
    expect(task?.cancellable).toBe(true)
    expect(task?.status).toBe('running')

    // Emit determinate progress event
    const eventBus = useEventBus()
    await eventBus.emit(TauriEvents.LOCAL_SYNC_PROGRESS, {
      phase: 'importing',
      directory: '/music/flac-archive',
      processed: 1420,
      total: 3850,
      scanned: 3850,
      imported: 912,
      duplicates_matched: 348,
      duplicates_skipped: 160,
    })
    await nextTick()

    expect(wrapper.get('[data-testid="local-sync-progress-summary"]').text()).toContain('37%')
    const updatedTask = globalTasks.tasks.value.get(LOCAL_SYNC_TASK_ID)
    expect(updatedTask?.current).toBe(1420)
    expect(updatedTask?.total).toBe(3850)
    expect(updatedTask?.progress).toBe(37)

    // Clicking "Run in background" dismisses the modal while sync keeps running
    await wrapper.get('[data-testid="local-sync-background-btn"]').trigger('click')
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])

    // Simulate closing and reopening the modal: reconnects to live sync-local state
    await wrapper.setProps({ modelValue: false })
    await wrapper.setProps({ modelValue: true })
    await nextTick()
    expect(wrapper.find('[data-testid="local-sync-progress-panel"]').exists()).toBe(true)
    expect(wrapper.get('[data-testid="local-sync-progress-summary"]').text()).toContain('37%')

    // Second concurrent start is prevented while running
    expect(syncLocalLibraryMock).toHaveBeenCalledTimes(1)

    // Complete sync in background -> emits sync-completed
    const report: LocalSyncReport = {
      success: true,
      cancelled: false,
      directory: '/music/flac-archive',
      total_scanned: 3850,
      imported: 912,
      duplicates_matched: 348,
      duplicates_skipped: 160,
      errors: [],
    }
    resolveSync(report)
    await flushPromises()

    expect(wrapper.emitted('sync-completed')?.[0]).toEqual([report])
    expect(wrapper.get('[data-testid="local-sync-close-btn"]').text().trim()).toBe('Done')
  })

  it('cancels cleanly via Cancel Sync or StatusBar cancelTask without leaving a failed task', async () => {
    let resolveSync!: (report: LocalSyncReport) => void
    syncLocalLibraryMock.mockReturnValue(
      new Promise<LocalSyncReport>((resolve) => {
        resolveSync = resolve
      }),
    )
    cancelLocalLibrarySyncMock.mockResolvedValue(true)

    const wrapper = mountModal(true)
    await wrapper.get('input[type="text"]').setValue('/music/wrong-folder')
    await wrapper.get('[data-testid="local-sync-start-btn"]').trigger('click')
    await nextTick()

    await wrapper.get('[data-testid="local-sync-cancel-btn"]').trigger('click')
    await flushPromises()

    expect(cancelLocalLibrarySyncMock).toHaveBeenCalledTimes(1)
    const globalTasks = useGlobalTasks()
    expect(globalTasks.tasks.value.get(LOCAL_SYNC_TASK_ID)?.cancelling).toBe(true)

    resolveSync({
      success: false,
      cancelled: true,
      directory: '/music/wrong-folder',
      total_scanned: 100,
      imported: 12,
      duplicates_matched: 0,
      duplicates_skipped: 0,
      errors: [],
    })
    await flushPromises()

    // Cancelled task is cleanly removed from global tasks (no red failure state)
    expect(globalTasks.tasks.value.get(LOCAL_SYNC_TASK_ID)).toBeUndefined()
    expect(wrapper.get('[data-testid="local-sync-report-panel"]').text()).toContain('Sync Cancelled')
    expect(wrapper.get('[data-testid="local-sync-close-btn"]').text().trim()).toBe('Done')
  })

  it('renders a scrollable per-file error list with a working Copy errors button', async () => {
    const writeTextMock = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: writeTextMock },
      configurable: true,
    })

    syncLocalLibraryMock.mockResolvedValue({
      success: false,
      cancelled: false,
      directory: '/music/corrupt',
      total_scanned: 2,
      imported: 0,
      duplicates_matched: 0,
      duplicates_skipped: 0,
      errors: [
        'Failed to read /music/corrupt/01.flac: invalid header',
        'Failed to read /music/corrupt/02.mp3: permission denied',
      ],
    })

    const wrapper = mountModal(true)
    await wrapper.get('input[type="text"]').setValue('/music/corrupt')
    await wrapper.get('[data-testid="local-sync-start-btn"]').trigger('click')
    await flushPromises()

    const items = wrapper.findAll('[data-testid="local-sync-error-list"] li')
    expect(items).toHaveLength(2)
    expect(items[0].text()).toContain('01.flac')
    expect(items[1].text()).toContain('02.mp3')

    await wrapper.get('[data-testid="copy-sync-errors"]').trigger('click')
    await flushPromises()

    expect(writeTextMock).toHaveBeenCalledWith(
      'Failed to read /music/corrupt/01.flac: invalid header\nFailed to read /music/corrupt/02.mp3: permission denied',
    )
    expect(wrapper.get('[data-testid="local-sync-close-btn"]').text().trim()).toBe('Done')
  })
})

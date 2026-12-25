/** #674: las descargas sin fichero se avisan y no cambian hasta que el usuario elige. */
import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { invoke } from '@tauri-apps/api/core'
import MissingDownloadsNotice from '@/components/MissingDownloadsNotice.vue'
import { useDialog } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'

let missing: number[] = []
let latest = '2026-12-24 10:00:00'
let onDisk: number[] = []

function calls(command: string) {
  return (invoke as unknown as { mock: { calls: [string, unknown][] } }).mock.calls.filter(call => call[0] === command)
}

async function mountNotice() {
  const wrapper = mount(MissingDownloadsNotice, { global: { stubs: { teleport: true } } })
  await flushPromises()
  return wrapper
}

function answerDialog(accept: boolean) {
  const dialog = useDialog()
  expect(dialog.dialogQueue.value).toHaveLength(1)
  dialog.resolveDialog(accept ? 'confirm' : null)
}

beforeEach(() => {
  resetMocks()
  ;(invoke as unknown as { mockClear: () => void }).mockClear()
  localStorage.clear()
  missing = [7, 9]
  onDisk = []
  latest = '2026-12-24 10:00:00'
  mockInvoke(async (command, args) => {
    if (command === 'get_missing_downloads') {
      if ((args as { recheck: boolean }).recheck) missing = missing.filter(id => !onDisk.includes(id))
      return {
        track_ids: missing,
        listed: missing.slice(0, 1).map(id => ({ track_id: id, title: `Song ${id}`, artist: 'Artist', file_path: `/Music/${id}.flac` })),
        latest: missing.length ? latest : null,
      } as never
    }
    if (command === 'forget_missing_downloads') {
      const removed = missing.length
      missing = []
      return removed as never
    }
    if (command === 'enqueue_downloads') missing = [] // en cola ya no cuentan
    return { jobId: 1 } as never
  })
})

describe('MissingDownloadsNotice', () => {
  it('says nothing when every file is on disk', async () => {
    missing = []
    const wrapper = await mountNotice()
    expect(wrapper.find('[data-testid="missing-downloads-notice"]').exists()).toBe(false)
  })

  it('stays dismissed until another file goes missing', async () => {
    const wrapper = await mountNotice()
    expect(wrapper.text()).toContain('2 downloaded files are no longer on disk')
    await wrapper.find('[aria-label="Keep them as they are"]').trigger('click')
    expect(wrapper.find('[data-testid="missing-downloads-notice"]').exists()).toBe(false)
    expect((await mountNotice()).find('[data-testid="missing-downloads-notice"]').exists()).toBe(false)

    latest = '2026-12-25 10:00:00'
    expect((await mountNotice()).find('[data-testid="missing-downloads-notice"]').exists()).toBe(true)
    expect(calls('forget_missing_downloads')).toHaveLength(0)
  })

  it('checks the disk again before listing them', async () => {
    onDisk = [7]
    const wrapper = await mountNotice()
    await wrapper.find('[data-testid="missing-downloads-review"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('/Music/9.flac')
    expect(wrapper.text()).not.toContain('/Music/7.flac')
  })

  it('removes the records only after confirming', async () => {
    const wrapper = await mountNotice()
    await wrapper.find('[data-testid="missing-downloads-review"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('And 1 more.')

    await wrapper.find('[data-testid="missing-downloads-forget"]').trigger('click')
    answerDialog(false)
    await flushPromises()
    expect(calls('forget_missing_downloads')).toHaveLength(0)

    await wrapper.find('[data-testid="missing-downloads-forget"]').trigger('click')
    answerDialog(true)
    await flushPromises()
    expect(calls('forget_missing_downloads')).toEqual([['forget_missing_downloads', { trackIds: [7, 9] }]])
    expect(wrapper.find('[data-testid="missing-downloads-notice"]').exists()).toBe(false)
    expect(wrapper.emitted('changed')).toHaveLength(1)
  })

  it('downloads every one of them again, not only the listed ones', async () => {
    const wrapper = await mountNotice()
    await wrapper.find('[data-testid="missing-downloads-review"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-testid="missing-downloads-again"]').trigger('click')
    await flushPromises()
    expect(calls('enqueue_downloads')[0][1]).toEqual({
      request: { target: 'redownload', trackIds: [7, 9], priority: 50, qualityPreference: undefined },
    })
    expect(wrapper.find('[data-testid="missing-downloads-notice"]').exists()).toBe(false)

    // La descarga falló: el aviso vuelve, porque nadie eligió dejarlas así.
    missing = [9]
    expect((await mountNotice()).find('[data-testid="missing-downloads-notice"]').exists()).toBe(true)
  })
})

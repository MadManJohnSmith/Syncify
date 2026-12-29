/** ADR-0030: el recorte viene apagado y las canciones recortadas solo se bajan otra vez si se pide. */
import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { invoke } from '@tauri-apps/api/core'
import SilenceTrimSection from '@/components/settings/SilenceTrimSection.vue'
import { useDialog } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'

let stored: Record<string, string> = {}
let trimmed: number[] = []
let unreadable = 0
let failing = ''

function calls(command: string) {
  return (invoke as unknown as { mock: { calls: [string, unknown][] } }).mock.calls.filter(call => call[0] === command)
}

async function mountSection() {
  const wrapper = mount(SilenceTrimSection)
  await flushPromises()
  const click = async (testId: string) => {
    await wrapper.find(`[data-testid="${testId}"]`).trigger('click')
    await flushPromises()
  }
  const isOn = () => wrapper.find('[data-testid="trim-digital-silence"]').attributes('aria-checked') === 'true'
  return { wrapper, click, isOn }
}

async function answerDialog(accept: boolean) {
  const dialog = useDialog()
  expect(dialog.dialogQueue.value).toHaveLength(1)
  dialog.resolveDialog(accept ? 'confirm' : null)
  await flushPromises()
}

beforeEach(() => {
  resetMocks()
  ;(invoke as unknown as { mockClear: () => void }).mockClear()
  stored = {}
  trimmed = [7, 9]
  unreadable = 0
  failing = ''
  mockInvoke(async (command, args) => {
    if (command === failing) throw new Error('disk is busy')
    if (command === 'get_kv_settings') return stored as never
    if (command === 'save_setting') {
      const { key, value } = args as { key: string; value: string }
      stored[key] = value
      return null as never
    }
    if (command === 'find_trimmed_downloads') {
      return {
        track_ids: trimmed,
        listed: trimmed.slice(0, 1).map(id => ({ track_id: id, title: `Song ${id}`, artist: 'Artist', missing_ms: 11900 })),
        unreadable,
      } as never
    }
    return { jobId: 1 } as never
  })
})

describe('SilenceTrimSection', () => {
  it('is off until the user turns it on, and remembers it', async () => {
    const first = await mountSection()
    expect(first.isOn()).toBe(false)
    await first.click('trim-digital-silence')
    expect(first.isOn()).toBe(true)
    expect((await mountSection()).isOn()).toBe(true)
  })

  it('stays as it was when the setting cannot be saved', async () => {
    failing = 'save_setting'
    const { wrapper, click, isOn } = await mountSection()
    await click('trim-digital-silence')
    expect(isOn()).toBe(false)
    expect(wrapper.text()).toContain('Could not save the setting')
  })

  it('looks at the files only when asked, and says how many were trimmed', async () => {
    unreadable = 3
    const { wrapper, click } = await mountSection()
    expect(calls('find_trimmed_downloads')).toHaveLength(0)
    await click('trimmed-find')
    const result = wrapper.find('[data-testid="trimmed-result"]').text()
    expect(result).toContain('2 songs were trimmed')
    expect(result).toContain('Artist - Song 7')
    expect(result).toContain('11.9 s missing')
    expect(result).toContain('And 1 more.')
    expect(result).toContain('3 files could not be read')
    expect(calls('enqueue_downloads')).toHaveLength(0)
  })

  it('offers nothing to download when no song was trimmed', async () => {
    trimmed = []
    const { wrapper, click } = await mountSection()
    await click('trimmed-find')
    expect(wrapper.text()).toContain('No trimmed songs found.')
    expect(wrapper.find('[data-testid="trimmed-again"]').exists()).toBe(false)
  })

  it('downloads every one of them again only after confirming', async () => {
    const { wrapper, click } = await mountSection()
    await click('trimmed-find')

    await click('trimmed-again')
    await answerDialog(false)
    expect(calls('enqueue_downloads')).toHaveLength(0)

    await click('trimmed-again')
    await answerDialog(true)
    expect(calls('enqueue_downloads').map(call => call[1])).toEqual([
      { request: { target: 'redownload', trackIds: [7, 9], priority: 50, qualityPreference: undefined } },
    ])
    expect(wrapper.find('[data-testid="trimmed-result"]').exists()).toBe(false)
  })

  it('keeps the list when the downloads cannot be queued', async () => {
    failing = 'enqueue_downloads'
    const { wrapper, click } = await mountSection()
    await click('trimmed-find')
    await click('trimmed-again')
    await answerDialog(true)
    expect(wrapper.text()).toContain('Could not queue the downloads')
    expect(wrapper.find('[data-testid="trimmed-again"]').exists()).toBe(true)
  })
})

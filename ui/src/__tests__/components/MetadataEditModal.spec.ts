import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import MetadataEditModal from '@/components/MetadataEditModal.vue'
import { resetLiveAnnouncer, useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { useDialog } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'

const baseTrack = {
  id: 42,
  title: 'Original Title',
  artist_name: 'Original Artist',
  album_name: 'Original Album',
  release_year: 2021,
  genre: 'Electronic',
  isrc: 'USRC17607839',
  bpm: 124,
  musical_key: 'Am',
  explicit: false,
}

function drainDialogs() {
  const { dialogQueue, resolveDialog } = useDialog()
  while (dialogQueue.value.length > 0) {
    resolveDialog(null)
  }
}

describe('MetadataEditModal dirty-state guard', () => {
  beforeEach(() => {
    resetMocks()
    drainDialogs()
    mockInvoke((cmd) => {
      if (cmd === 'ediciones_de_pista') return []
      if (cmd === 'update_track_metadata') return { ...baseTrack, title: 'Saved Title' }
      if (cmd === 'get_track_detail') return { track: { ...baseTrack, title: 'Saved Title' } }
      return null
    })
  })

  afterEach(() => {
    drainDialogs()
    document.body.innerHTML = ''
  })

  it('closes immediately on backdrop click and Escape when clean', async () => {
    const { dialogQueue } = useDialog()
    const wrapper = mount(MetadataEditModal, {
      props: { modelValue: true, track: baseTrack },
      attachTo: document.body,
    })
    await flushPromises()

    expect(document.body.querySelector('[data-testid="metadata-modal-unsaved-indicator"]')).toBeNull()

    const backdrop = document.body.querySelector('.modal-backdrop') as HTMLElement
    backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(0)
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])

    await wrapper.setProps({ modelValue: false })
    await flushPromises()
    await wrapper.setProps({ modelValue: true })
    await flushPromises()

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(0)
    expect(wrapper.emitted('update:modelValue')?.[1]).toEqual([false])

    wrapper.unmount()
  })

  it('prompts before closing on backdrop click, Escape, and Cancel when dirty', async () => {
    const { activeDialog, resolveDialog } = useDialog()
    const wrapper = mount(MetadataEditModal, {
      props: { modelValue: true, track: baseTrack },
      attachTo: document.body,
    })
    await flushPromises()

    const titleInput = document.body.querySelector('#metadata-edit-form input[type="text"]') as HTMLInputElement
    titleInput.value = 'Edited Title'
    titleInput.dispatchEvent(new Event('input'))
    await flushPromises()

    expect(document.body.querySelector('[data-testid="metadata-modal-unsaved-indicator"]')).not.toBeNull()

    // Backdrop click -> keep editing keeps modal open
    const backdrop = document.body.querySelector('.modal-backdrop') as HTMLElement
    backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog(null)
    await flushPromises()
    expect(wrapper.emitted('update:modelValue')).toBeUndefined()

    // Escape -> keep editing keeps modal open
    backdrop.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog(null)
    await flushPromises()
    expect(wrapper.emitted('update:modelValue')).toBeUndefined()

    // Cancel -> discard closes modal
    const cancelBtn = Array.from(document.body.querySelectorAll('button')).find(
      (b) => b.textContent?.trim() === 'Cancel',
    ) as HTMLButtonElement
    cancelBtn.click()
    await flushPromises()
    expect(activeDialog.value?.confirmLabel).toBe('Discard changes')
    resolveDialog('confirm')
    await flushPromises()
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])

    wrapper.unmount()
  })

  it('resets dirty state on save so modal closes without prompting', async () => {
    const { dialogQueue } = useDialog()
    const wrapper = mount(MetadataEditModal, {
      props: { modelValue: true, track: baseTrack },
      attachTo: document.body,
    })
    await flushPromises()

    const titleInput = document.body.querySelector('#metadata-edit-form input[type="text"]') as HTMLInputElement
    titleInput.value = 'Saved Title'
    titleInput.dispatchEvent(new Event('input'))
    await flushPromises()
    expect(document.body.querySelector('[data-testid="metadata-modal-unsaved-indicator"]')).not.toBeNull()

    const form = document.body.querySelector('#metadata-edit-form') as HTMLFormElement
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await flushPromises()

    expect(dialogQueue.value).toHaveLength(0)
    expect(wrapper.emitted('saved')).toHaveLength(1)
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])

    wrapper.unmount()
  })

  it('ignores leading/trailing whitespace and empty number strings so untouched fields stay clean', async () => {
    const trackWithNulls = { ...baseTrack, release_year: null, bpm: null, genre: null }
    const wrapper = mount(MetadataEditModal, {
      props: { modelValue: true, track: trackWithNulls },
      attachTo: document.body,
    })
    await flushPromises()

    const titleInput = document.body.querySelector('#metadata-edit-form input[type="text"]') as HTMLInputElement
    titleInput.value = '  Original Title  '
    titleInput.dispatchEvent(new Event('input'))
    await flushPromises()

    expect(document.body.querySelector('[data-testid="metadata-modal-unsaved-indicator"]')).toBeNull()
    wrapper.unmount()
  })

  it('links required title and artist inputs to ErrorMessage via aria-invalid and aria-describedby', async () => {
    const wrapper = mount(MetadataEditModal, {
      props: { modelValue: true, track: baseTrack },
      attachTo: document.body,
    })
    await flushPromises()

    const inputs = document.body.querySelectorAll('#metadata-edit-form input[type="text"]')
    const titleInput = inputs[0] as HTMLInputElement
    const artistInput = inputs[1] as HTMLInputElement
    expect(titleInput.getAttribute('aria-required')).toBe('true')
    expect(artistInput.getAttribute('aria-required')).toBe('true')
    expect(titleInput.getAttribute('aria-invalid')).toBeNull()
    expect(artistInput.getAttribute('aria-invalid')).toBeNull()

    // Blank title triggers inline validation error linked to the title input
    titleInput.value = '   '
    titleInput.dispatchEvent(new Event('input'))
    await flushPromises()

    const form = document.body.querySelector('#metadata-edit-form') as HTMLFormElement
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await flushPromises()

    const errorId = titleInput.getAttribute('aria-describedby')
    expect(titleInput.getAttribute('aria-invalid')).toBe('true')
    expect(errorId).toBeTruthy()
    const alertEl = document.getElementById(errorId!)
    expect(alertEl).not.toBeNull()
    expect(useLiveAnnouncer().assertiveMessage.value).toMatch(/title/i)
    expect(artistInput.getAttribute('aria-invalid')).toBeNull()
    resetLiveAnnouncer()

    // Restore valid title and simulate backend save error -> links both required inputs
    mockInvoke((cmd) => {
      if (cmd === 'ediciones_de_pista') return []
      if (cmd === 'update_track_metadata') throw new Error('Database busy')
      return null
    })
    titleInput.value = 'Valid Title'
    titleInput.dispatchEvent(new Event('input'))
    await flushPromises()

    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await flushPromises()

    expect(titleInput.getAttribute('aria-invalid')).toBe('true')
    expect(artistInput.getAttribute('aria-invalid')).toBe('true')
    expect(titleInput.getAttribute('aria-describedby')).toBe(errorId)
    expect(artistInput.getAttribute('aria-describedby')).toBe(errorId)

    wrapper.unmount()
  })
})

import { describe, it, expect, beforeEach } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import axe from 'axe-core'
import { nextFormId } from '@/utils/formId'
import BaseInput from '@/components/settings/BaseInput.vue'
import BaseSelect from '@/components/settings/BaseSelect.vue'
import PathSelector from '@/components/settings/PathSelector.vue'
import SliderInput from '@/views/settings/SliderInput.vue'
import MetadataEditModal from '@/components/MetadataEditModal.vue'
import ToastNotifications from '@/components/ToastNotifications.vue'
import SmartRuleGroupEditor from '@/components/playlists/SmartRuleGroupEditor.vue'
import SmartPlaylistBuilder from '@/components/playlists/SmartPlaylistBuilder.vue'
import SettingsDownloads from '@/views/settings/SettingsDownloads.vue'
import SettingsFolders from '@/views/settings/SettingsFolders.vue'
import LocalLibrarySyncModal from '@/components/LocalLibrarySyncModal.vue'
import DownloadFavoritesModal from '@/components/DownloadFavoritesModal.vue'
import { prompt as openPromptDialog } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '@/__tests__/setup'

async function expectNoLabelViolations(container: Element) {
  const results = await axe.run(container, {
    runOnly: {
      type: 'rule',
      values: ['label', 'select-name'],
    },
  })
  expect(results.violations).toEqual([])
}

describe('formId helper', () => {
  it('generates deterministic, unique IDs across consecutive calls', () => {
    const a = nextFormId('sample')
    const b = nextFormId('sample')
    expect(a).not.toBe(b)
    expect(a).toMatch(/^sample-\d+$/)
    expect(b).toMatch(/^sample-\d+$/)
  })
})

describe('shared settings form primitives', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((cmd) => {
      if (cmd === 'validate_directory_path') {
        return { valid: true, error_message: null }
      }
      return undefined
    })
  })

  it('BaseInput wires label for/id, subtitle aria-describedby, unique IDs, and passes axe label checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const a = mount(BaseInput, {
      attachTo: host,
      props: {
        label: 'Proxy host',
        modelValue: '127.0.0.1',
        subtitle: 'Hostname or IP address',
      },
    })
    const b = mount(BaseInput, {
      attachTo: host,
      props: {
        label: 'Proxy port',
        modelValue: '8080',
      },
    })

    const inputA = a.find('input').element as HTMLInputElement
    const labelA = a.find('label').element as HTMLLabelElement
    const subtitleA = a.find('p').element as HTMLParagraphElement
    const inputB = b.find('input').element as HTMLInputElement

    expect(inputA.id).toBeTruthy()
    expect(labelA.htmlFor).toBe(inputA.id)
    expect(inputA.labels?.[0]).toBe(labelA)
    expect(inputA.getAttribute('aria-describedby')).toBe(subtitleA.id)
    expect(inputB.id).toBeTruthy()
    expect(inputA.id).not.toBe(inputB.id)

    await expectNoLabelViolations(host)

    a.unmount()
    b.unmount()
    host.remove()
  })

  it('BaseInput honors an explicit id prop', () => {
    const wrapper = mount(BaseInput, {
      props: {
        id: 'custom-host-input',
        label: 'Host',
        modelValue: '',
      },
    })
    expect(wrapper.find('label').attributes('for')).toBe('custom-host-input')
    expect(wrapper.find('input').attributes('id')).toBe('custom-host-input')
  })

  it('BaseInput wires error, required, aria-invalid, combined aria-describedby, and persistent role="alert"', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const wrapper = mount(BaseInput, {
      attachTo: host,
      props: {
        id: 'proxy-port',
        label: 'Proxy port',
        modelValue: '',
        subtitle: 'Port number from 1 to 65535',
        required: true,
      },
    })

    const input = wrapper.find('input')
    const liveRegion = wrapper.find('[aria-live="assertive"]')
    expect(liveRegion.exists()).toBe(true)
    expect(liveRegion.text()).toBe('')
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    expect(input.attributes('aria-required')).toBe('true')
    expect(input.attributes('aria-invalid')).toBeUndefined()
    expect(input.attributes('aria-describedby')).toBe('proxy-port-subtitle')

    await wrapper.setProps({ error: 'Enter a port between 1 and 65535.' })
    await nextTick()

    expect(input.attributes('aria-invalid')).toBe('true')
    expect(input.attributes('aria-describedby')).toBe('proxy-port-error proxy-port-subtitle')
    const errorEl = wrapper.find('#proxy-port-error')
    expect(errorEl.exists()).toBe(true)
    expect(errorEl.attributes('role')).toBe('alert')
    expect(errorEl.text()).toBe('Enter a port between 1 and 65535.')
    expect(liveRegion.element.contains(errorEl.element)).toBe(true)

    await expectNoLabelViolations(host)

    wrapper.unmount()
    host.remove()
  })

  it('BaseSelect wires error, required, aria-invalid, combined aria-describedby, and persistent role="alert"', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const wrapper = mount(BaseSelect, {
      attachTo: host,
      props: {
        id: 'audio-codec',
        label: 'Codec',
        subtitle: 'Preferred output codec',
        modelValue: '',
        options: ['flac', 'mp3'],
        required: true,
      },
    })

    const select = wrapper.find('select')
    const liveRegion = wrapper.find('[aria-live="assertive"]')
    expect(liveRegion.exists()).toBe(true)
    expect(liveRegion.text()).toBe('')
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    expect(select.attributes('aria-required')).toBe('true')
    expect(select.attributes('aria-invalid')).toBeUndefined()
    expect(select.attributes('aria-describedby')).toBe('audio-codec-subtitle')

    await wrapper.setProps({ error: 'Select an audio codec.' })
    await nextTick()

    expect(select.attributes('aria-invalid')).toBe('true')
    expect(select.attributes('aria-describedby')).toBe('audio-codec-error audio-codec-subtitle')
    const errorEl = wrapper.find('#audio-codec-error')
    expect(errorEl.exists()).toBe(true)
    expect(errorEl.attributes('role')).toBe('alert')
    expect(errorEl.text()).toBe('Select an audio codec.')
    expect(liveRegion.element.contains(errorEl.element)).toBe(true)

    await expectNoLabelViolations(host)

    wrapper.unmount()
    host.remove()
  })

  it('BaseSelect wires label for/id, optional subtitle aria-describedby, unique IDs, and passes axe checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const a = mount(BaseSelect, {
      attachTo: host,
      props: {
        label: 'Format',
        subtitle: 'Preferred audio format',
        modelValue: 'flac',
        options: [
          { label: 'FLAC', value: 'flac' },
          { label: 'MP3', value: 'mp3' },
        ],
      },
    })
    const b = mount(BaseSelect, {
      attachTo: host,
      props: {
        label: 'Fallback',
        modelValue: 'mp3',
        options: ['flac', 'mp3'],
      },
    })

    const selectA = a.find('select').element as HTMLSelectElement
    const labelA = a.find('label').element as HTMLLabelElement
    const subtitleA = a.find('p').element as HTMLParagraphElement
    const selectB = b.find('select').element as HTMLSelectElement

    expect(selectA.id).toBeTruthy()
    expect(labelA.htmlFor).toBe(selectA.id)
    expect(selectA.labels?.[0]).toBe(labelA)
    expect(selectA.getAttribute('aria-describedby')).toBe(subtitleA.id)
    expect(selectA.id).not.toBe(selectB.id)

    await expectNoLabelViolations(host)

    a.unmount()
    b.unmount()
    host.remove()
  })

  it('PathSelector pairs label for/id, links subtitle and error via aria-describedby, and toggles aria-invalid', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const a = mount(PathSelector, {
      attachTo: host,
      props: {
        label: 'Downloads folder',
        modelValue: '/music/downloads',
        subtitle: 'Where new audio files are saved.',
      },
    })
    const b = mount(PathSelector, {
      attachTo: host,
      props: {
        label: 'Staging folder',
        modelValue: '/music/staging',
      },
    })

    const inputA = a.find('input').element as HTMLInputElement
    const labelA = a.find('label').element as HTMLLabelElement
    const inputB = b.find('input').element as HTMLInputElement

    expect(inputA.id).toBeTruthy()
    expect(labelA.htmlFor).toBe(inputA.id)
    expect(inputA.labels?.[0]).toBe(labelA)
    expect(inputA.id).not.toBe(inputB.id)
    expect(inputA.getAttribute('aria-invalid')).toBe('false')
    expect(inputA.getAttribute('aria-describedby')).toBe(`${inputA.id}-subtitle`)

    await expectNoLabelViolations(host)

    // Trigger invalid relative path validation
    await (a.vm as unknown as { validatePath: (p: string) => Promise<boolean> }).validatePath('relative/path')
    await nextTick()

    const errorEl = a.find('[data-testid="path-error-msg"]').element as HTMLParagraphElement
    expect(inputA.getAttribute('aria-invalid')).toBe('true')
    expect(inputA.getAttribute('aria-describedby')).toBe(errorEl.id)

    a.unmount()
    b.unmount()
    host.remove()
  })

  it('SliderInput uses a real <label for> paired with range input, wires aria-describedby, and passes axe checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const a = mount(SliderInput, {
      attachTo: host,
      props: {
        label: 'Title weight',
        modelValue: 5,
        subtitle: 'Score weight for track titles',
        tooltip: 'Higher values increase title importance.',
      },
    })
    const b = mount(SliderInput, {
      attachTo: host,
      props: {
        label: 'Artist weight',
        modelValue: 4,
      },
    })

    const inputA = a.find('input[type="range"]').element as HTMLInputElement
    const labelA = a.find('label').element as HTMLLabelElement
    const tooltipA = a.find('[role="tooltip"]').element as HTMLElement
    const inputB = b.find('input[type="range"]').element as HTMLInputElement

    expect(inputA.id).toBeTruthy()
    expect(labelA.htmlFor).toBe(inputA.id)
    expect(inputA.labels?.[0]).toBe(labelA)
    expect(inputA.id).not.toBe(inputB.id)
    const described = (inputA.getAttribute('aria-describedby') || '').split(' ')
    expect(described).toContain(tooltipA.id)
    expect(described).toContain(`${inputA.id}-subtitle`)

    await expectNoLabelViolations(host)

    a.unmount()
    b.unmount()
    host.remove()
  })
})

describe('modal and view form label associations', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('MetadataEditModal pairs all 8 text/number inputs with <label for> and passes axe checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const wrapper = mount(MetadataEditModal, {
      attachTo: host,
      props: {
        modelValue: true,
        track: {
          id: 1,
          title: 'Track',
          artist: 'Artist',
          album: 'Album',
          year: 2024,
          genre: 'Rock',
          isrc: 'USRC17607839',
          bpm: 120,
          musicalKey: 'C',
          explicit: false,
        },
      },
      global: {
        stubs: {
          Teleport: true,
          EdicionesDePista: true,
        },
      },
    })
    await nextTick()

    const form = wrapper.find('#metadata-edit-form').element
    const textAndNumberInputs = Array.from(
      form.querySelectorAll<HTMLInputElement>('input:not([type="checkbox"])')
    )
    expect(textAndNumberInputs).toHaveLength(8)
    for (const input of textAndNumberInputs) {
      expect(input.id).toBeTruthy()
      expect(input.labels && input.labels.length).toBeGreaterThan(0)
    }

    await expectNoLabelViolations(form)

    wrapper.unmount()
    host.remove()
  })

  it('ToastNotifications binds prompt input via aria-labelledby to the dialog title and passes axe checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const wrapper = mount(ToastNotifications, {
      attachTo: host,
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    const dialogPromise = openPromptDialog('Enter a new name', {
      title: 'Rename playlist',
      placeholder: 'Playlist name',
    })
    await nextTick()

    const input = wrapper.find('input.dialog-input').element as HTMLInputElement
    const labelledBy = input.getAttribute('aria-labelledby')
    expect(labelledBy).toBeTruthy()
    const titleEl = host.querySelector(`#${labelledBy}`)
    expect(titleEl?.textContent?.trim()).toBe('Rename playlist')

    await expectNoLabelViolations(host)

    // Clean up open dialog state
    await wrapper.find('.dialog-cancel').trigger('click')
    await dialogPromise

    wrapper.unmount()
    host.remove()
  })

  it('SmartRuleGroupEditor and SmartPlaylistBuilder label all compact controls and pass axe checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const groupWrapper = mount(SmartRuleGroupEditor, {
      attachTo: host,
      props: {
        modelValue: {
          match: 'all',
          rules: [
            { field: 'title', operator: 'contains', value: 'love' },
            { field: 'favorite', operator: 'is', value: 'true' },
          ],
        },
      },
    })

    const builderWrapper = mount(SmartPlaylistBuilder, {
      attachTo: host,
      props: {
        modelValue: {
          version: 2,
          match: 'all',
          rules: [{ field: 'artist', operator: 'contains', value: 'bach' }],
          sort: { field: 'title', direction: 'asc' },
          limit: 50,
        },
      },
    })

    await expectNoLabelViolations(host)

    groupWrapper.unmount()
    builderWrapper.unmount()
    host.remove()
  })

  it('SettingsDownloads and SettingsFolders pair all fields with labels and pass axe checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const downloadsWrapper = mount(SettingsDownloads, {
      attachTo: host,
      global: {
        stubs: {
          RejectedDownloadsSection: true,
          AutoDownloadNewFavoritesToggle: true,
          SilenceTrimSection: true,
        },
      },
    })
    const foldersWrapper = mount(SettingsFolders, {
      attachTo: host,
    })
    await nextTick()

    const downloadsControls = Array.from(
      (downloadsWrapper.element as HTMLElement).querySelectorAll<HTMLInputElement | HTMLSelectElement>('input, select')
    )
    for (const control of downloadsControls) {
      expect(control.labels && control.labels.length).toBeGreaterThan(0)
    }
    const downloadsExplicit = Array.from(
      (downloadsWrapper.element as HTMLElement).querySelectorAll<HTMLInputElement | HTMLSelectElement>('input:not([type="checkbox"]), select')
    )
    expect(downloadsExplicit).toHaveLength(2)
    for (const field of downloadsExplicit) {
      expect(field.id).toBeTruthy()
      expect(field.labels && field.labels.length).toBeGreaterThan(0)
    }

    const foldersControls = Array.from(
      (foldersWrapper.element as HTMLElement).querySelectorAll<HTMLInputElement | HTMLSelectElement>('input, select')
    )
    for (const control of foldersControls) {
      expect(control.labels && control.labels.length).toBeGreaterThan(0)
    }
    const foldersExplicit = Array.from(
      (foldersWrapper.element as HTMLElement).querySelectorAll<HTMLInputElement | HTMLSelectElement>('input:not([type="checkbox"]), select')
    )
    expect(foldersExplicit).toHaveLength(6)
    for (const field of foldersExplicit) {
      expect(field.id).toBeTruthy()
      expect(field.labels && field.labels.length).toBeGreaterThan(0)
    }

    await expectNoLabelViolations(host)

    downloadsWrapper.unmount()
    foldersWrapper.unmount()
    host.remove()
  })

  it('LocalLibrarySyncModal and DownloadFavoritesModal pass axe label checks', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const localSync = mount(LocalLibrarySyncModal, {
      attachTo: host,
      props: { modelValue: true },
      global: { stubs: { Teleport: true } },
    })

    const downloadFavs = mount(DownloadFavoritesModal, {
      attachTo: host,
      props: { modelValue: true },
      global: { stubs: { Teleport: true } },
    })
    await nextTick()

    await expectNoLabelViolations(host)

    localSync.unmount()
    downloadFavs.unmount()
    host.remove()
  })
})

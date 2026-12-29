/**
 * #430 — builder visual: el preview usa exactamente el JSON del documento y
 * se puede cancelar una evaluación en vuelo.
 */
import { describe, expect, it, vi, beforeEach } from 'vitest'
import { defineComponent, nextTick, ref } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import SmartPlaylistBuilder from '@/components/playlists/SmartPlaylistBuilder.vue'
import type { SmartPlaylistRuleGroup, SmartPlaylistRulesDocument } from '@/api/types'
import { mockInvoke, resetMocks } from '../setup'

function mountBuilder(initial: SmartPlaylistRulesDocument) {
    const Host = defineComponent({
        components: { SmartPlaylistBuilder },
        setup() {
            const doc = ref<SmartPlaylistRulesDocument>(initial)
            return { doc }
        },
        template: '<SmartPlaylistBuilder v-model="doc" />',
    })
    return mount(Host)
}

describe('SmartPlaylistBuilder', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
    })

    it('cancela un preview en vuelo e ignora su respuesta tardía', async () => {
        const doc: SmartPlaylistRulesDocument = {
            version: 2,
            match: 'all',
            rules: [{ field: 'genre', operator: 'contains', value: 'Rock' }],
            sort: null,
            limit: null,
        }
        let resolvePreview: (value: unknown) => void = () => undefined
        mockInvoke((cmd) => {
            if (cmd === 'preview_smart_playlist') {
                return new Promise(resolve => {
                    resolvePreview = resolve
                })
            }
            return null
        })

        const wrapper = mountBuilder(doc)
        await wrapper.find('[data-testid="smart-preview-refresh"]').trigger('click')
        await nextTick()

        const cancel = wrapper.find('[data-testid="smart-preview-cancel"]')
        expect(cancel.exists()).toBe(true)
        await cancel.trigger('click')

        resolvePreview({ count: 9, offset: 0, limit: 20, tracks: [] })
        await flushPromises()
        await nextTick()

        expect(wrapper.find('[data-testid="smart-preview-cancelled"]').exists()).toBe(true)
        expect(wrapper.find('[data-testid="smart-preview-count"]').exists()).toBe(false)
    })

    it('edita grupos anidados y el límite con topes', async () => {
        const doc: SmartPlaylistRulesDocument = {
            version: 2,
            match: 'all',
            rules: [],
            sort: null,
            limit: null,
        }
        const wrapper = mountBuilder(doc)

        await wrapper.find('[data-testid="smart-add-group"]').trigger('click')
        const groups = wrapper.findAll('[data-testid="smart-rule-group"]')
        expect(groups).toHaveLength(2)

        const nestedAddRule = groups[1].find('[data-testid="smart-add-rule"]')
        await nestedAddRule.trigger('click')
        const nestedGroup = wrapper.findAll('[data-testid="smart-rule-group"]')[1]
        await nestedGroup.find('[data-testid="smart-group-match"]').setValue('any')

        const limitToggle = wrapper.find('[data-testid="smart-limit-toggle"]')
        await limitToggle.setValue(true)
        const limitInput = wrapper.find('[data-testid="smart-limit-input"]')
        await limitInput.setValue('10001')
        await limitInput.trigger('change')

        const updated = (wrapper.vm as unknown as { doc: SmartPlaylistRulesDocument }).doc
        const nested = updated.rules[0] as SmartPlaylistRuleGroup
        expect(nested.match).toBe('any')
        expect(nested.rules).toEqual([{ field: 'genre', operator: 'contains', value: '' }])
        expect(updated.limit).toBe(10_000)
    })

    it('renders preview errors with role="alert"', async () => {
        const doc: SmartPlaylistRulesDocument = {
            version: 2,
            match: 'all',
            rules: [{ field: 'genre', operator: 'contains', value: 'Rock' }],
            sort: null,
            limit: null,
        }
        mockInvoke((cmd) => {
            if (cmd === 'preview_smart_playlist') {
                return Promise.reject(new Error('Invalid rule syntax'))
            }
            return null
        })

        const wrapper = mountBuilder(doc)
        await wrapper.find('[data-testid="smart-preview-refresh"]').trigger('click')
        await flushPromises()
        await nextTick()

        const errorEl = wrapper.find('[data-testid="smart-preview-error"]')
        expect(errorEl.exists()).toBe(true)
        expect(errorEl.attributes('role')).toBe('alert')
        expect(errorEl.text()).toContain('Invalid rule syntax')
    })
})

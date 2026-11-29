/**
 * #430 — builder visual: el preview usa exactamente el JSON del documento y
 * se puede cancelar una evaluación en vuelo.
 */
import { describe, expect, it, vi, beforeEach } from 'vitest'
import { defineComponent, nextTick, ref } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import SmartPlaylistBuilder from '@/components/playlists/SmartPlaylistBuilder.vue'
import type { SmartPlaylistRuleGroup, SmartPlaylistRulesDocument } from '@/api/types'
import { serializeSmartPlaylistRules } from '@/utils/smartPlaylistRules'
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

    it('previsualiza el recuento y la primera página con el JSON anidado del builder', async () => {
        const doc: SmartPlaylistRulesDocument = {
            version: 2,
            match: 'all',
            rules: [
                { field: 'genre', operator: 'is', value: 'Rock' },
                {
                    match: 'any',
                    rules: [
                        { field: 'playCount', operator: 'greaterThan', value: '10' },
                        { field: 'favorite', operator: 'is', value: 'true' },
                    ],
                },
            ],
            sort: { field: 'playCount', direction: 'desc' },
            limit: 100,
        }
        let capturedArgs: any = null
        mockInvoke((cmd, args) => {
            if (cmd === 'preview_smart_playlist') {
                capturedArgs = args
                return {
                    count: 2,
                    offset: 0,
                    limit: 20,
                    tracks: [
                        { id: 1, title: 'Bohemian Rhapsody', artistName: 'Queen', playCount: 12, isFavorite: true, downloaded: true },
                        { id: 2, title: 'Love of My Life', artistName: 'Queen', playCount: 3, isFavorite: false, downloaded: false },
                    ],
                }
            }
            return null
        })

        const wrapper = mountBuilder(doc)
        await wrapper.find('[data-testid="smart-preview-refresh"]').trigger('click')
        await flushPromises()

        expect(capturedArgs.rulesJson).toBe(serializeSmartPlaylistRules(doc))
        expect(JSON.parse(capturedArgs.rulesJson).rules[1]).toMatchObject({ match: 'any' })
        expect(wrapper.find('[data-testid="smart-preview-count"]').text()).toContain('2 tracks')
        expect(wrapper.find('[data-testid="smart-preview-tracks"]').text()).toContain('Bohemian Rhapsody')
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
})

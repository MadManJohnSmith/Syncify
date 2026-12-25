/**
 * LibraryDataRepair.spec.ts — #81/#890: datos guardados por arreglar.
 *
 * «Check data» no aplica nada; aplicar solo viaja tras confirmar el diálogo y
 * la vista dice dónde quedó la copia.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import LibraryDataRepair from '@/components/LibraryDataRepair.vue'
import { mockInvoke, resetMocks } from '../setup'

const BEFORE = {
    isrcFixable: 7,
    isrcConflicts: 1,
    datesFixable: 14,
    appleFixable: 800,
    appleUnresolved: 34,
    tracksWithoutIsrc: 1557,
    duplicateGroups: 16,
}
const AFTER = { ...BEFORE, isrcFixable: 0, datesFixable: 0, appleFixable: 0 }

function click(testid: string): void {
    ;(document.querySelector(`[data-testid="${testid}"]`) as HTMLButtonElement).click()
}

describe('LibraryDataRepair', () => {
    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    it('counts first and repairs only after the confirmation', async () => {
        const calls: string[] = []
        mockInvoke((cmd) => {
            calls.push(cmd)
            if (cmd === 'preview_library_repair') return BEFORE
            if (cmd === 'apply_library_repair')
                return { before: BEFORE, after: AFTER, backup: '/data/before.db.bak' }
            return null
        })
        const wrapper = mount(LibraryDataRepair, { attachTo: document.body })

        await wrapper.find('[data-testid="data-repair-check"]').trigger('click')
        await flushPromises()
        expect(wrapper.text()).toContain('821')
        await wrapper.find('[data-testid="data-repair-apply"]').trigger('click')
        await flushPromises()
        expect(calls).not.toContain('apply_library_repair')

        click('data-repair-confirm-button')
        await flushPromises()

        expect(calls).toContain('apply_library_repair')
        expect(wrapper.text()).toContain('/data/before.db.bak')
        expect(
            (wrapper.find('[data-testid="data-repair-apply"]').element as HTMLButtonElement).disabled
        ).toBe(true)
        wrapper.unmount()
    })
})

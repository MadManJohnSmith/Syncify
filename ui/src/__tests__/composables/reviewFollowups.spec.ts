/** Regresiones de las revisiones de las olas 1–3 (composables compartidos). */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { computed, defineComponent, h, KeepAlive, nextTick, ref } from 'vue'
import { resetGlobalTasks, useGlobalTasks } from '@/composables/useGlobalTasks'
import { useEscapeLayer } from '@/composables/useEscapeLayer'
import { getRegisteredShortcuts, registerShortcut } from '@/composables/useKeyboardShortcuts'
import { useMetadataSettings } from '@/composables/useMetadataSettings'
import { reloadSettingsAfterRestore } from '@/composables/reloadSettings'
import { resetScrollMemoryForTests, useScrollMemory } from '@/composables/useScrollMemory'
import { mockInvoke, resetMocks } from '../setup'

beforeEach(() => {
  resetMocks()
  resetGlobalTasks()
  resetScrollMemoryForTests()
})

describe('tareas de sincronización', () => {
  it('reintenta la cuenta pedida aunque no llegara ningún progreso, no la de una tanda anterior', async () => {
    const calls: unknown[] = []
    mockInvoke((cmd, args) => {
      if (cmd === 'sync_service') {
        calls.push(args)
        return { success: true, errors: [] }
      }
      return null
    })
    const tasks = useGlobalTasks()
    tasks.startSyncTask('qobuz', undefined, 3)
    tasks.startSyncTask('qobuz', undefined, 7)
    tasks.completeTask('sync-qobuz', false, 'busy', { requiresAuth: false })

    await tasks.retryTask('sync-qobuz')

    expect(calls[0]).toMatchObject({ accountId: 7 })
  })

  it('un reintento que pide iniciar sesión queda así y no se repite', async () => {
    mockInvoke(cmd => cmd === 'sync_service'
      ? { success: false, errors: ['RequiresAuth: session expired'] }
      : null)
    const tasks = useGlobalTasks()
    tasks.startSyncTask('qobuz')
    tasks.completeTask('sync-qobuz', false, 'busy', { requiresAuth: false })

    await tasks.retryTask('sync-qobuz')

    expect(tasks.tasks.value.get('sync-qobuz')?.status).toBe('requires_auth')
    expect(await tasks.retryTask('sync-qobuz')).toBe(false)
  })

  it('el reinicio cancela los borrados pendientes', () => {
    vi.useFakeTimers()
    const tasks = useGlobalTasks()
    tasks.startSyncTask('qobuz')
    tasks.completeTask('sync-qobuz', true)
    resetGlobalTasks()
    tasks.startSyncTask('qobuz')
    tasks.updateTask('sync-qobuz', { status: 'completed' })

    vi.advanceTimersByTime(5000)

    expect(tasks.tasks.value.has('sync-qobuz')).toBe(true)
    vi.useRealTimers()
  })
})

describe('Escape en una vista retenida', () => {
  it('suelta la tecla al desactivarse y la recupera al volver', async () => {
    const close = vi.fn()
    const Panel = defineComponent({
      setup() {
        useEscapeLayer(() => true, close)
        return () => h('div')
      },
    })
    const Other = defineComponent({ setup: () => () => h('span') })
    const shown = ref(true)
    const wrapper = mount(defineComponent({
      setup: () => () => h(KeepAlive, null, { default: () => h(shown.value ? Panel : Other) }),
    }))
    const escape = () => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }))

    shown.value = false
    await nextTick()
    escape()
    expect(close).not.toHaveBeenCalled()

    shown.value = true
    await nextTick()
    escape()
    expect(close).toHaveBeenCalledTimes(1)
    wrapper.unmount()
  })
})

describe('atajos', () => {
  it('quitar un registro no se lleva otro que comparte la función', () => {
    const handler = () => {}
    const first = registerShortcut('Ctrl+Y', handler, { description: 'first' })
    const second = registerShortcut('Ctrl+Y', handler, { description: 'second' })

    first()

    expect(getRegisteredShortcuts().find(b => b.keys === 'Ctrl+Y')?.description).toBe('second')
    second()
  })
})

describe('ajustes de metadatos', () => {
  it('vuelve al último guardado confirmado, no a una copia anterior', async () => {
    const replies: Array<{ ok: () => void, fail: () => void }> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_metadata_preferences') return { multi_value_separator: ';' }
      if (cmd === 'update_metadata_preferences') {
        const sent = Object.values(args as Record<string, unknown>)[0] as Record<string, unknown>
        return new Promise((resolve, reject) => {
          replies.push({ ok: () => resolve({ ...sent }), fail: () => reject(new Error('disk full')) })
        })
      }
      return null
    })
    const store = useMetadataSettings()
    await store.loadSettings()

    store.settings.multi_value_separator = '|'
    const first = store.saveSettings()
    store.settings.multi_value_separator = '/'
    const second = store.saveSettings()
    await flushPromises()
    replies[0].ok()
    await first
    replies[1].fail()
    await expect(second).rejects.toThrow('disk full')

    expect(store.settings.multi_value_separator).toBe('|')
  })
})

describe('recarga tras restaurar', () => {
  it('avisa al llamador si un cargador no pudo leer', async () => {
    mockInvoke(cmd => {
      if (cmd === 'get_metadata_preferences') throw new Error('database is locked')
      return null
    })

    await expect(reloadSettingsAfterRestore()).rejects.toThrow('database is locked')
  })

  it('resetea tint y apariencia a fábrica cuando el backup restaurado omite claves de apariencia', async () => {
    const { setTintIntensity, tintIntensity, TINT_STORAGE_KEY } = await import('@/composables/useTint')
    mockInvoke(() => ({}))
    setTintIntensity(0.3)
    expect(tintIntensity.value).toBe(0.3)
    expect(localStorage.getItem(TINT_STORAGE_KEY)).toBe('0.3')

    mockInvoke(cmd => {
      if (cmd === 'get_kv_settings') return {}
      if (
        cmd === 'get_quality_preferences' ||
        cmd === 'get_service_preferences' ||
        cmd === 'get_service_sync_settings' ||
        cmd === 'get_services' ||
        cmd === 'get_accounts'
      ) {
        return []
      }
      return null
    })
    await reloadSettingsAfterRestore()

    expect(tintIntensity.value).toBe(1)
    expect(document.documentElement.style.getPropertyValue('--tint-k')).toBe('1')
    expect(localStorage.getItem(TINT_STORAGE_KEY)).toBe('1')
  })
})

describe('memoria de scroll', () => {
  it('olvida la posición cuando la lista vuelve arriba a propósito', async () => {
    const Harness = defineComponent({
      setup() {
        const container = ref<HTMLElement | null>(null)
        const memory = useScrollMemory(container, computed(() => 'list'))
        return { container, ...memory }
      },
      template: '<div ref="container" />',
    })
    const first = mount(Harness)
    first.element.scrollTop = 400
    first.element.dispatchEvent(new Event('scroll'))
    // El reinicio deja el scroll en 0 sin disparar `scroll`.
    first.element.scrollTop = 0
    first.vm.forget()
    first.unmount()

    const second = mount(Harness)
    second.vm.restore()

    expect(second.element.scrollTop).toBe(0)
  })
})

/**
 * DownloadsViewUx.spec.ts — #795: coherencia con Biblioteca y mejoras de uso.
 *
 * Cubre lo que esta pestaña hace ahora además de listar: fallos agrupados por
 * motivo con su acción (reintentar, revisar), acciones masivas que llaman al
 * wrapper correcto, estados vacíos, historial plegable y teclado.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, confirm: confirmMock, confirmDestructive: confirmMock }
})

const pushMock = vi.hoisted(() => vi.fn())
vi.mock('vue-router', () => ({
  useRouter: () => ({ push: pushMock }),
  useRoute: () => ({ query: {} }),
}))

import DownloadsView from '@/views/DownloadsView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'

const row = (id: number, status: string, extra: Record<string, unknown> = {}) => ({
  id,
  track_id: 100 + id,
  target_title: `Row ${id}`,
  target_artist: 'Artist',
  service_name: 'qobuz',
  status,
  progress_percent: 0,
  error_message: null,
  created_at: '2026-08-17T04:00:00Z',
  ...extra,
})

const worker = { running: true, paused: false, active_downloads: 0, max_concurrent: 3, is_running: true, is_paused: false }

interface Install {
  rows?: Array<Record<string, unknown>>
  stats?: Record<string, unknown>
}

function install({ rows = [], stats }: Install = {}) {
  mockInvoke((command) => {
    if (command === 'get_queue') return rows.map((r) => ({ ...r }))
    if (command === 'get_queue_stats') {
      return stats ?? {
        total: rows.length,
        queued: rows.filter((r) => r.status === 'queued').length,
        downloading: rows.filter((r) => r.status === 'downloading').length,
        completed: rows.filter((r) => r.status === 'complete').length,
        failed: rows.filter((r) => r.status === 'failed').length,
      }
    }
    if (command === 'get_worker_status') return worker
    if (command === 'get_download_jobs') return []
    if (command === 'retry_failed_by_class') return 4
    return undefined
  })
}

async function mountView() {
  const wrapper = mount(DownloadsView, { attachTo: document.body })
  await flushPromises()
  return wrapper
}

const shownIds = (wrapper: ReturnType<typeof mount>) =>
  wrapper.findAll('.queue-row[data-testid]').map((r) => Number(r.attributes('data-row-id')))

describe('DownloadsView — coherencia y mejoras (#795)', () => {
  beforeEach(() => {
    resetMocks()
    pushMock.mockReset()
    confirmMock.mockReset()
    confirmMock.mockResolvedValue(true)
    try { localStorage.removeItem('syncify.downloads.historyCollapsed') } catch { /* sin almacenamiento */ }
  })

  describe('cabecera', () => {
    it('usa las píldoras de Biblioteca con los contadores reales y el total', async () => {
      install({ rows: [row(1, 'queued')], stats: { total: 10, queued: 3, downloading: 2, completed: 4, failed: 1 } })
      const wrapper = await mountView()

      const pills = wrapper.findAll('[data-testid="queue-counts"] .status-pill').map((pill) => pill.text())
      expect(pills).toHaveLength(4)
      expect(pills[0]).toMatch(/Active:\s*2/)
      expect(pills[1]).toMatch(/Queued:\s*3/)
      expect(pills[2]).toMatch(/Completed:\s*4/)
      expect(pills[3]).toMatch(/Failed:\s*1/)
      expect(wrapper.find('[data-testid="queue-total"]').text()).toBe('10 Tracks')
      expect(wrapper.find('h1').text()).toBe('Downloads')
      wrapper.unmount()
    })
  })

  describe('fallos agrupados por motivo', () => {
    const rows = [
      row(1, 'failed', { failure_class: 'identity_conflict' }),
      row(2, 'failed', { failure_class: 'identity_conflict' }),
      row(3, 'failed', { failure_class: 'timeout' }),
    ]
    const stats = { total: 3, queued: 0, downloading: 0, completed: 0, failed: 3, failure_classes: { identity_conflict: 2, timeout: 1 } }

    it('un grupo de identidad explica el fallo y «Review matches» abre la cola de revisión', async () => {
      install({ rows, stats })
      const wrapper = await mountView()

      await wrapper.find('[data-testid="cause-identity"]').trigger('click')
      await flushPromises()
      expect(shownIds(wrapper)).toEqual([1, 2])
      expect(wrapper.find('[data-testid="cause-what"]').text()).toContain('edition could not be confirmed')

      await wrapper.find('[data-testid="cause-action-review"]').trigger('click')
      expect(pushMock).toHaveBeenCalledWith({ path: '/reviews', query: { tab: 'identity' } })
      wrapper.unmount()
    })

    it('«Retry these» reintenta por clase y no toca el resto', async () => {
      install({ rows, stats })
      const wrapper = await mountView()

      await wrapper.find('[data-testid="cause-identity"]').trigger('click')
      await wrapper.find('[data-testid="retry-cause"]').trigger('click')
      await flushPromises()
      expect(invoke).toHaveBeenCalledWith('retry_failed_by_class', { classes: ['identity_conflict'] })
      expect(invoke).not.toHaveBeenCalledWith('retry_failed_downloads', expect.anything())
      wrapper.unmount()
    })

    it('la fila de un conflicto de identidad conserva «Search catalog» como primera acción y ofrece revisar en el panel', async () => {
      install({ rows, stats })
      const wrapper = await mountView()

      const failed = wrapper.find('[data-testid="download-row-1"]')
      expect(failed.find('[data-testid="row-action"]').text()).toBe('Search catalog')
      await failed.trigger('click')
      await flushPromises()
      await wrapper.find('[data-testid="detail-action-review"]').trigger('click')
      expect(pushMock).toHaveBeenCalledWith({ path: '/reviews', query: { tab: 'identity' } })
      wrapper.unmount()
    })
  })

  describe('acciones masivas', () => {
    it('«Retry all failed» llama a retry_failed_downloads', async () => {
      install({ rows: [row(1, 'failed', { failure_class: 'timeout' })], stats: { total: 1, queued: 0, downloading: 0, completed: 0, failed: 1, failure_classes: { timeout: 1 } } })
      const wrapper = await mountView()

      await wrapper.find('[data-testid="retry-all-failed"]').trigger('click')
      await flushPromises()
      expect(invoke).toHaveBeenCalledWith('retry_failed_downloads')
      wrapper.unmount()
    })

    it('«Clear completed» pide confirmación y limpia solo lo completado', async () => {
      install({ rows: [row(1, 'complete'), row(2, 'queued')] })
      const wrapper = await mountView()

      const clear = wrapper.find('[data-testid="clear-completed"]')
      expect(clear.attributes('disabled')).toBeUndefined()
      confirmMock.mockResolvedValueOnce(false)
      await clear.trigger('click')
      await flushPromises()
      expect(invoke).not.toHaveBeenCalledWith('clear_queue', expect.anything())

      await clear.trigger('click')
      await flushPromises()
      expect(invoke).toHaveBeenCalledWith('clear_queue', { status: 'complete' })
      wrapper.unmount()
    })

    it('«Clear completed» queda deshabilitado sin completadas', async () => {
      install({ rows: [row(1, 'queued')] })
      const wrapper = await mountView()
      expect(wrapper.find('[data-testid="clear-completed"]').attributes('disabled')).toBeDefined()
      wrapper.unmount()
    })

    it('«Clear failed» (peligro) vive en More y llama a clear_failed_downloads', async () => {
      install({ rows: [row(1, 'failed')] })
      const wrapper = await mountView()

      const clear = wrapper.find('[data-testid="clear-failed"]')
      expect(clear.classes()).toContain('text-error')
      await clear.trigger('click')
      await flushPromises()
      expect(invoke).toHaveBeenCalledWith('clear_failed_downloads')
      wrapper.unmount()
    })
  })

  describe('estados vacíos', () => {
    it('cola vacía: dice «No downloads yet» y ofrece descargar favoritos o abrir la biblioteca', async () => {
      install({ rows: [] })
      const wrapper = await mountView()

      expect(wrapper.find('[data-testid="downloads-empty-title"]').text()).toBe('No downloads yet')
      await wrapper.find('[data-testid="empty-open-library"]').trigger('click')
      expect(pushMock).toHaveBeenCalledWith('/library')
      wrapper.unmount()
    })

    it('con un filtro que no encuentra nada ofrece limpiar los filtros y los limpia', async () => {
      install({ rows: [row(1, 'queued')] })
      const wrapper = await mountView()

      await wrapper.find('input[placeholder*="Filter queue"]').setValue('zzz-nothing')
      await flushPromises()
      expect(wrapper.find('[data-testid="downloads-empty-title"]').text()).toBe('No tracks match these filters')

      await wrapper.find('[data-testid="empty-clear-filters"]').trigger('click')
      await flushPromises()
      expect(shownIds(wrapper)).toEqual([1])
      expect((wrapper.find('input[placeholder*="Filter queue"]').element as HTMLInputElement).value).toBe('')
      wrapper.unmount()
    })

    it('una pestaña vacía solo informa, sin botones', async () => {
      install({ rows: [row(1, 'queued')] })
      const wrapper = await mountView()

      await wrapper.find('[data-testid="tab-failed"]').trigger('click')
      expect(wrapper.find('[data-testid="downloads-empty-title"]').text()).toBe('No failed downloads')
      expect(wrapper.find('[data-testid="downloads-empty"] button').exists()).toBe(false)
      wrapper.unmount()
    })
  })

  describe('historial plegable', () => {
    const rows = [row(1, 'downloading'), row(2, 'failed'), row(3, 'queued'), row(4, 'complete'), row(5, 'complete')]

    it('plegarlo deja solo activas, fallos y cola, y se recuerda', async () => {
      install({ rows })
      const wrapper = await mountView()
      expect(shownIds(wrapper)).toEqual([1, 2, 3, 4, 5])

      const toggle = wrapper.find('[data-testid="history-toggle"]')
      expect(toggle.text()).toContain('Hide history')
      expect(toggle.text()).toContain('2')
      await toggle.trigger('click')
      expect(shownIds(wrapper)).toEqual([1, 2, 3])
      expect(wrapper.find('[data-testid="history-toggle"]').text()).toContain('Show history')
      expect(wrapper.find('[data-testid="history-toggle"]').attributes('aria-expanded')).toBe('false')
      expect(localStorage.getItem('syncify.downloads.historyCollapsed')).toBe('1')
      wrapper.unmount()

      // Al volver a abrir la vista, sigue plegado.
      install({ rows })
      const again = await mountView()
      expect(shownIds(again)).toEqual([1, 2, 3])
      await again.find('[data-testid="history-toggle"]').trigger('click')
      expect(shownIds(again)).toEqual([1, 2, 3, 4, 5])
      again.unmount()
    })

    it('la pestaña «Done» sigue mostrando lo completado aunque el historial esté plegado', async () => {
      install({ rows })
      const wrapper = await mountView()
      await wrapper.find('[data-testid="history-toggle"]').trigger('click')
      await wrapper.find('[data-testid="tab-completed"]').trigger('click')
      expect(shownIds(wrapper)).toEqual([4, 5])
      expect(wrapper.find('[data-testid="history-toggle"]').exists()).toBe(false)
      wrapper.unmount()
    })
  })

  describe('teclado', () => {
    const rows = [row(1, 'queued'), row(2, 'failed', { failure_class: 'timeout' }), row(3, 'complete')]

    it('las flechas mueven el foco entre filas, Home/End saltan y Enter abre el detalle', async () => {
      install({ rows })
      const wrapper = await mountView()
      const focused = () => (document.activeElement as HTMLElement | null)?.dataset.rowId

      // Orden de la lista: fallos, cola, hechas.
      expect(shownIds(wrapper)).toEqual([2, 1, 3])
      await wrapper.find('[data-row-id="2"]').trigger('keydown', { key: 'ArrowDown' })
      await flushPromises()
      expect(focused()).toBe('1')

      await wrapper.find('[data-row-id="1"]').trigger('keydown', { key: 'End' })
      await flushPromises()
      expect(focused()).toBe('3')

      await wrapper.find('[data-row-id="3"]').trigger('keydown', { key: 'ArrowUp' })
      await flushPromises()
      expect(focused()).toBe('1')

      await wrapper.find('[data-row-id="1"]').trigger('keydown', { key: 'Home' })
      await flushPromises()
      expect(focused()).toBe('2')

      await wrapper.find('[data-row-id="2"]').trigger('keydown', { key: 'Enter' })
      expect(wrapper.find('[data-testid="download-detail"]').exists()).toBe(true)
      await wrapper.find('[data-row-id="2"]').trigger('keydown', { key: 'Escape' })
      expect(wrapper.find('[data-testid="download-detail"]').exists()).toBe(false)
      wrapper.unmount()
    })

    it('R reintenta la fila fallida y Supr pide quitarla', async () => {
      install({ rows })
      const wrapper = await mountView()

      await wrapper.find('[data-row-id="2"]').trigger('keydown', { key: 'r' })
      await flushPromises()
      expect(invoke).toHaveBeenCalledWith('retry_queue_item', { queueId: 2 })

      await wrapper.find('[data-row-id="3"]').trigger('keydown', { key: 'Delete' })
      await flushPromises()
      expect(confirmMock).toHaveBeenCalled()
      expect(invoke).toHaveBeenCalledWith('remove_from_queue', { queueId: 3 })
      wrapper.unmount()
    })

    it('las filas son elementos de lista con etiqueta accesible y la activa tiene barra de progreso', async () => {
      install({ rows: [row(1, 'downloading', { progress_percent: 40 })] })
      const wrapper = await mountView()

      const active = wrapper.find('[data-row-id="1"]')
      expect(active.attributes('role')).toBe('listitem')
      expect(active.attributes('aria-label')).toContain('Row 1 by Artist')
      expect(active.attributes('tabindex')).toBe('0')
      expect(active.find('[role="progressbar"]').exists()).toBe(true)
      wrapper.unmount()
    })

    it('el informe de cola usa etiquetas claras con tooltips en vez de jerga interna', async () => {
      mockInvoke((command) => {
        if (command === 'get_queue') return [row(1, 'queued')]
        if (command === 'get_queue_stats') return { total: 1, queued: 1, downloading: 0, completed: 0, failed: 0 }
        if (command === 'get_worker_status') return worker
        if (command === 'get_download_jobs') return []
        if (command === 'audit_download_queue') {
          return { source_locked_count: 12, stale_source_count: 2, audio_files: 8, lrc_files: 5, cover_files: 8, booklet_files: 1 }
        }
        return undefined
      })
      const wrapper = await mountView()
      await wrapper.find('[data-testid="more-menu"]').trigger('click')
      await wrapper.find('[data-testid="queue-report-toggle"]').trigger('click')
      await flushPromises()

      const report = wrapper.find('[data-testid="queue-report"]')
      expect(report.exists()).toBe(true)
      expect(report.text()).not.toMatch(/Source locked|Stale \/ 404|\bLRC\b/)

      const matched = report.find('[data-testid="report-matched-sources"]')
      const unavailable = report.find('[data-testid="report-unavailable-sources"]')
      const lyrics = report.find('[data-testid="report-synced-lyrics"]')
      expect(matched.text()).toMatch(/Matched sources\s*12/)
      expect(matched.attributes('title')).toBeTruthy()
      expect(unavailable.text()).toMatch(/Unavailable sources\s*2/)
      expect(unavailable.attributes('title')).toBeTruthy()
      expect(lyrics.text()).toMatch(/Synced lyrics\s*5/)
      expect(lyrics.attributes('title')).toBeTruthy()
      wrapper.unmount()
    })
  })
})

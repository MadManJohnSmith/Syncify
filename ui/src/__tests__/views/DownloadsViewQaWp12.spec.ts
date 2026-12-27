/**
 * QA de cierre de beta, WP-12: cada caso reproduce un fallo de Descargas.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import DownloadsView from '@/views/DownloadsView.vue'
import { OPEN_SEARCH_EVENT } from '@/utils/searchEvents'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

const pushMock = vi.hoisted(() => vi.fn())
vi.mock('vue-router', () => ({
  useRouter: () => ({ push: pushMock }),
  useRoute: () => ({ query: {} }),
}))

type Row = Record<string, unknown>

const row = (id: number, status: string, extra: Row = {}): Row => ({
  id,
  track_id: 100 + id,
  target_title: `Row ${id}`,
  target_artist: 'Artist',
  service_name: 'qobuz',
  status,
  progress_percent: 0,
  error_message: null,
  created_at: '2026-12-01T00:00:00Z',
  ...extra,
})

const sent: Array<[string, unknown]> = []

function install(rows: Row[], stats: Row = {}, answers: Record<string, () => unknown> = {}) {
  sent.length = 0
  mockInvoke((command, args) => {
    sent.push([command, args])
    if (command in answers) return answers[command]()
    if (command === 'get_queue') {
      const wanted = (args as { statusFilter?: string }).statusFilter
      const scheduled = (r: Row) => r.status === 'failed' && Boolean(r.next_attempt_at)
      return rows
        .filter((r) => (wanted === 'retry_scheduled' ? scheduled(r) : r.status === wanted))
        .map((r) => ({ ...r }))
    }
    if (command === 'get_queue_stats') {
      const count = (status: string) => rows.filter((r) => r.status === status).length
      return {
        total: rows.length,
        queued: count('queued'),
        downloading: count('downloading'),
        completed: count('complete'),
        failed: count('failed'),
        cancelled: count('cancelled'),
        ...stats,
      }
    }
    if (command === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
    if (command === 'get_download_jobs') return []
    return undefined
  })
}

let wrapper: ReturnType<typeof mount>

async function mountView() {
  wrapper = mount(DownloadsView, { attachTo: document.body })
  await flushPromises()
  return wrapper
}

const menu = () => wrapper.find('[data-testid="more-menu"]')

beforeEach(() => {
  resetMocks()
  pushMock.mockReset()
})

afterEach(() => {
  wrapper.unmount()
})

describe('DownloadsView — WP-12', () => {
  it.each([
    ['open-settings', 'general'],
    ['open-settings-concurrency', 'sync'],
    ['open-settings-quality', 'quality'],
    ['open-settings-naming', 'folders'],
  ])('D-12/X-41: %s abre la pestaña %s de Settings, sin panel propio', async (testid, tab) => {
    install([])
    await mountView()
    await wrapper.find(`[data-testid="${testid}"]`).trigger('click')
    expect(pushMock).toHaveBeenCalledWith({ path: '/settings', query: { tab } })
    expect(document.querySelector('.download-settings-panel')).toBeNull()
  })

  it.each([
    ['rejected_quality', 'quality'],
    ['filesystem_failed', 'general'],
  ])('D-11: el fallo %s lleva a la pestaña %s', async (failure_class, tab) => {
    install([row(1, 'failed', { failure_class })])
    await mountView()
    await wrapper.find('[data-testid="download-row-1"] [data-testid="row-action"]').trigger('click')
    expect(pushMock).toHaveBeenCalledWith({ path: '/settings', query: { tab } })
  })

  it('D-27: «Search catalog» abre el buscador en los catálogos con la pista', async () => {
    install([row(1, 'failed', { failure_class: 'region_restricted' })])
    await mountView()
    const heard = vi.fn()
    window.addEventListener(OPEN_SEARCH_EVENT, heard)
    await wrapper.find('[data-testid="download-row-1"] [data-testid="row-action"]').trigger('click')
    window.removeEventListener(OPEN_SEARCH_EVENT, heard)
    expect(heard.mock.calls[0][0].detail).toEqual({ query: 'Row 1 Artist', tab: 'providers' })
  })

  it('D-04: una fila bloqueada dice por qué y ofrece reconectar ese servicio', async () => {
    install([
      row(1, 'queued', { blocked_reason: 'auth' }),
      row(2, 'queued', { blocked_reason: 'provider_down', service_name: 'tidal' }),
    ])
    await mountView()

    const blocked = wrapper.find('[data-testid="download-row-1"]')
    expect(blocked.text()).toMatch(/Waiting: Qobuz sign-in expired/)
    expect(wrapper.find('[data-testid="download-row-2"]').text()).toMatch(/Tidal is not responding/)
    expect(wrapper.text()).not.toMatch(/Waiting for a slot/)
    await blocked.find('[data-testid="row-reconnect"]').trigger('click')
    expect(pushMock).toHaveBeenCalledWith({ path: '/accounts', query: { service: 'qobuz' } })
  })

  it('D-17: píldoras, pestañas y total cuadran, con reintentos en cola y canceladas listadas', async () => {
    const later = '2099-01-01 00:00:00'
    const rows = [
      row(1, 'queued'),
      row(2, 'failed', { next_attempt_at: later }),
      row(3, 'failed'),
      row(4, 'cancelled'),
      row(5, 'cancelled', { failure_class: 'no_provider' }),
    ]
    install(rows, { retry_scheduled: 1 })
    await mountView()

    const tab = (name: string) => wrapper.find(`[data-testid="tab-${name}"]`).text().replace(/\D/g, '')
    expect([tab('all'), tab('queued'), tab('failed'), tab('cancelled')]).toEqual(['5', '2', '1', '2'])
    await wrapper.find('[data-testid="tab-cancelled"]').trigger('click')
    expect(wrapper.findAll('.queue-row').map((r) => Number(r.attributes('data-row-id')))).toEqual([4, 5])
  })

  it('D-09: una cancelada se vuelve a encolar desde su fila', async () => {
    install([row(4, 'cancelled', { requested_quality: 'lossless' })], {}, {
      enqueue_downloads: () => ({ jobId: 1, selected: 1, enqueued: 1 }),
    })
    await mountView()
    await wrapper.find('[data-testid="row-requeue"]').trigger('click')
    await flushPromises()
    const call = sent.find(([command]) => command === 'enqueue_downloads')
    // El backend copia la edición y las opciones de la fila; la vista solo la señala.
    expect(call?.[1]).toEqual({ request: { target: 'requeue', queueId: 4 } })
  })

  it('D-09: un doble clic encola una vez y una pista ya en cola no lo ofrece', async () => {
    install([row(4, 'cancelled'), row(5, 'cancelled', { track_id: 500 }), row(6, 'queued', { track_id: 500 })], {}, {
      enqueue_downloads: () => ({ jobId: 1 }),
    })
    await mountView()
    const buttons = wrapper.findAll('[data-testid="row-requeue"]')
    expect(buttons).toHaveLength(1)
    buttons[0].trigger('click')
    buttons[0].trigger('click')
    await flushPromises()
    expect(sent.filter(([command]) => command === 'enqueue_downloads')).toHaveLength(1)
  })

  it('D-07: el informe cuenta los ficheros auditados y no inventa nada al completar', async () => {
    install([row(1, 'downloading')], { deduplicated: 3, missing_sources: 2 }, {
      audit_download_queue: () => ({ audio_files: 7, lrc_files: 5, cover_files: 2, booklet_files: 1 }),
    })
    await mountView()
    await wrapper.find('[data-testid="queue-report-toggle"]').trigger('click')
    await flushPromises()
    emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'complete', percent: 100, terminal: true })
    await flushPromises()

    const report = wrapper.find('[data-testid="queue-report"]').text().replace(/\s+/g, ' ')
    for (const figure of ['Audio 7', 'Synced lyrics 5', 'Covers 2', 'Booklets 1', 'Already queued or downloaded 3', 'Missing sources 2']) {
      expect(report).toContain(figure)
    }
  })

  it('D-23: el menú «More» se cierra al pulsar fuera', async () => {
    install([])
    await mountView()
    await menu().trigger('click')
    expect(menu().attributes('aria-expanded')).toBe('true')
    document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    await flushPromises()
    expect(menu().attributes('aria-expanded')).toBe('false')
  })

  it('D-25: dos pulsaciones seguidas suman dos', async () => {
    install([], {}, { set_max_concurrent_downloads: () => new Promise(() => {}) })
    await mountView()
    await wrapper.find('[data-testid="concurrency-more"]').trigger('click')
    await wrapper.find('[data-testid="concurrency-more"]').trigger('click')
    expect(wrapper.find('[data-testid="concurrency-value"]').text()).toBe('5 parallel')
  })

  it('D-29: una completada sin fichero no dice Done', async () => {
    install([row(1, 'complete', { missing_since: '2026-12-20 00:00:00' })])
    await mountView()
    const gone = wrapper.find('[data-testid="download-row-1"]')
    expect(gone.text()).toMatch(/File missing/)
    expect(gone.text()).not.toMatch(/Done/)
  })

  it('D-32: el 100 % de la transferencia no marca la fila como hecha', async () => {
    install([row(1, 'downloading')])
    await mountView()
    emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'downloading', percent: 100, phase: 'tagging' })
    await flushPromises()
    expect(wrapper.find('[data-testid="active-download-1"]').exists()).toBe(true)
    expect(wrapper.find('.completed-item').exists()).toBe(false)
  })

  it('X-57: mientras se lee la cola no afirma que nada coincida', async () => {
    install([], {}, { get_queue: () => new Promise(() => {}) })
    await mountView()
    await wrapper.find('input[placeholder*="Filter queue"]').setValue('zzz')
    expect(wrapper.find('[data-testid="downloads-empty-title"]').text()).not.toMatch(/No tracks match/)
  })
})

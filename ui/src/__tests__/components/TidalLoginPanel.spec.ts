/**
 * #800: el login de Tidal abre la URL PKCE en el navegador del sistema y la UI
 * ofrece «Open in my browser», «Copy» y el campo de pegado con «Finish». Ningún
 * camino de este panel abre una ventana de login propia.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import { TauriEvents } from '@/api/tauri'
import TidalLoginPanel from '@/components/TidalLoginPanel.vue'
import { resetLiveAnnouncer, useLiveAnnouncer } from '@/composables/useLiveAnnouncer'

const LINK = 'https://login.tidal.com/authorize?client_id=test'

interface Call { command: string; args?: Record<string, unknown> }

function installBackend(calls: Call[], opts: { offered: boolean; failOpen?: boolean }) {
  mockInvoke((command, args) => {
    calls.push({ command, args })
    if (command === 'get_tidal_login_link') return LINK
    if (command === 'tidal_login_fallback_offered') return opts.offered
    if (command === 'open_tidal_login_in_browser') {
      if (opts.failOpen) throw new Error('no browser')
      return null
    }
    if (command === 'submit_tidal_login_redirect') return null
    return null
  })
}

async function mountPanel() {
  const wrapper = mount(TidalLoginPanel, { props: { profileKey: 'pk-tidal' } })
  await flushPromises()
  return wrapper
}

describe('TidalLoginPanel (#800)', () => {
  beforeEach(() => {
    resetMocks()
    resetLiveAnnouncer()
    vi.clearAllMocks()
  })

  it('muestra enlace, «Open in my browser», «Copy», el campo de pegado y «Finish» en cuanto el backend lo ofrece', async () => {
    const calls: Call[] = []
    installBackend(calls, { offered: true })
    const wrapper = await mountPanel()

    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="login-browser-hint-tidal"]').exists()).toBe(false)
    expect((wrapper.find('[data-testid="tidal-login-link"]').element as HTMLInputElement).value).toBe(LINK)
    expect(wrapper.find('[data-testid="tidal-login-open-browser"]').text()).toBe('Open in my browser')
    expect(wrapper.find('[data-testid="tidal-login-copy"]').text()).toBe('Copy')
    expect(wrapper.find('[data-testid="tidal-login-redirect"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-submit"]').text()).toBe('Finish')
    wrapper.unmount()
  })

  it('«Open in my browser» usa el opener del sistema del backend y ningún comando de ventana', async () => {
    const calls: Call[] = []
    installBackend(calls, { offered: true })
    const wrapper = await mountPanel()

    await wrapper.find('[data-testid="tidal-login-open-browser"]').trigger('click')
    await flushPromises()

    expect(calls.find(c => c.command === 'open_tidal_login_in_browser')?.args).toEqual({ profileKey: 'pk-tidal' })
    // Ninguna otra vía de lanzamiento: ni `start_account_login` ni nada de ventanas.
    expect(calls.map(c => c.command).filter(c => /window|webview|start_/.test(c))).toEqual([])
    wrapper.unmount()
  })

  it('si el navegador no se puede abrir, lo dice y deja copiar el enlace a mano', async () => {
    const calls: Call[] = []
    installBackend(calls, { offered: true, failOpen: true })
    const wrapper = await mountPanel()

    await wrapper.find('[data-testid="tidal-login-open-browser"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="tidal-login-error"]').text()).toContain('Could not open the browser')
    expect(useLiveAnnouncer().assertiveMessage.value).toContain('Could not open the browser')
    expect(wrapper.find('[data-testid="tidal-login-link"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('«Copy» copia el enlace de autorización', async () => {
    const calls: Call[] = []
    installBackend(calls, { offered: true })
    const writeText = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    const wrapper = await mountPanel()

    await wrapper.find('[data-testid="tidal-login-copy"]').trigger('click')
    await flushPromises()

    expect(writeText).toHaveBeenCalledWith(LINK)
    wrapper.unmount()
  })

  it('«Finish» queda deshabilitado sin dirección y envía la pegada al backend', async () => {
    const calls: Call[] = []
    installBackend(calls, { offered: true })
    const wrapper = await mountPanel()

    const submit = wrapper.find('[data-testid="tidal-login-submit"]')
    expect(submit.attributes('disabled')).toBeDefined()
    const redirect = 'https://tidal.com/android/login/auth?code=abc'
    await wrapper.find('[data-testid="tidal-login-redirect"]').setValue(redirect)
    await submit.trigger('click')
    await flushPromises()

    expect(calls.find(c => c.command === 'submit_tidal_login_redirect')?.args)
      .toEqual({ profileKey: 'pk-tidal', redirectUrl: redirect })
    wrapper.unmount()
  })

  it('sin oferta (device code) solo muestra la pista; el evento del backend despliega el pegado', async () => {
    const calls: Call[] = []
    installBackend(calls, { offered: false })
    const wrapper = await mountPanel()

    expect(wrapper.find('[data-testid="login-browser-hint-tidal"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(false)

    // Un evento de otro intento no cuenta.
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_FALLBACK, { service: 'tidal', profile_key: 'otro' })
    await flushPromises()
    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(false)

    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_FALLBACK, { service: 'tidal', profile_key: 'pk-tidal' })
    await flushPromises()
    expect(wrapper.find('[data-testid="tidal-login-browser"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('redacts URLs, credentials, strips stack backtraces, and truncates long errors to 300 chars', async () => {
    const longSuffix = 'x'.repeat(350)
    mockInvoke((command) => {
      if (command === 'get_tidal_login_link') return LINK
      if (command === 'tidal_login_fallback_offered') return true
      if (command === 'submit_tidal_login_redirect') {
        throw new Error(
          `Auth failed at https://login.tidal.com/cb?code=secret with Bearer tok123 and access_token=abc456 ${longSuffix}\nstack backtrace:\n  0: rust_begin_unwind`,
        )
      }
      return null
    })

    const wrapper = await mountPanel()
    await wrapper.find('[data-testid="tidal-login-redirect"]').setValue('https://tidal.com/cb?code=1')
    await wrapper.find('[data-testid="tidal-login-submit"]').trigger('click')
    await flushPromises()

    const alertText = wrapper.find('[data-testid="tidal-login-error"]').text()
    expect(useLiveAnnouncer().assertiveMessage.value).toBe(alertText)
    expect(alertText).toContain('[URL hidden]')
    expect(alertText).toContain('[credential hidden]')
    expect(alertText).not.toContain('https://login.tidal.com')
    expect(alertText).not.toContain('tok123')
    expect(alertText).not.toContain('abc456')
    expect(alertText).not.toContain('stack backtrace')
    expect(alertText.length).toBeLessThanOrEqual(300)
    wrapper.unmount()
  })
})

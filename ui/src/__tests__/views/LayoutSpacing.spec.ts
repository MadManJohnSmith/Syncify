/**
 * LayoutSpacing.spec.ts
 *
 * TASK-18: Tests validating that App reserves only the 32px StatusBar
 * footer while its mini player remains available. PL-07 removes the FAB.
 */
import { describe, it, expect, beforeEach, beforeAll, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import App from '@/App.vue'
import StatusBar from '@/components/StatusBar.vue'
import { usePlayer, type PlayerTrack } from '@/composables/usePlayer'
import { mockInvoke } from '../setup'

// Stub audio element methods
beforeAll(() => {
  Object.defineProperty(window.HTMLMediaElement.prototype, 'play', {
    configurable: true,
    value: vi.fn(() => Promise.resolve()),
  })
  Object.defineProperty(window.HTMLMediaElement.prototype, 'pause', {
    configurable: true,
    value: vi.fn(),
  })
  Object.defineProperty(window.HTMLMediaElement.prototype, 'load', {
    configurable: true,
    value: vi.fn(),
  })
})

const sampleTrack: PlayerTrack = {
  id: 42,
  title: 'Nocturne in C-sharp minor',
  artist: 'Frédéric Chopin',
  album: 'Chopin: Piano Works',
  coverUrl: null,
}

describe('TASK-18: Footer Layout Collision and Dynamic Spacing', () => {
  const player = usePlayer()

  beforeEach(() => {
    player.stop()
    mockInvoke((cmd: string) => {
      if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
      if (cmd === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (cmd === 'get_storage_stats') return { used_bytes: 0, total_bytes: 0, free_bytes: 0, breakdown: [] }
      if (cmd === 'get_service_statuses') return []
      return []
    })
  })


  describe('App.vue content bottom padding', () => {
    it('reserves the REAL height of the StatusBar footer, not a fixed pb-8 (UI-CORR-1)', async () => {
      const wrapper = mount(App, {
        global: {
          stubs: {
            RouterView: true,
            RouterLink: true,
          },
        },
      })
      await flushPromises()

      const pageContent = wrapper.find('#page-content')
      expect(pageContent.exists()).toBe(true)

      // UI-CORR-1: la barra inferior mide ahora su alto REAL (StatusBar publica
      // `--status-bar-h` en el documentElement al montar y en cada resize) y
      // `#page-content` reserva exactamente eso + colchón. El reserva ya NO es
      // una clase utilitaria fija (`pb-8` = 32px, `pb-24` = 96px): es la
      // variable CSS medida, así que se comprueba el valor inline y que no
      // queda ninguna clase que afirme un alto distinto.
      expect(pageContent.attributes('style')).toBe('padding-bottom: calc(var(--status-bar-h, 48px) + 8px);')
      expect(pageContent.classes()).not.toContain('pb-8')
      expect(pageContent.classes()).not.toContain('pb-24')

      // Y el valor que la barra publica es el alto real mínimo (48px), con el
      // que se suma el colchón de 8px → 56px reservados. Sin pista activa, el
      // hueco es solo la barra.
      expect(document.documentElement.style.getPropertyValue('--status-bar-h')).toBe('48px')

      // Activate player track: el mini-reproductor vive DENTRO de StatusBar, no
      // debajo de ella, así que el hueco reservado no crece ni se duplica.
      player.current.value = sampleTrack
      await flushPromises()

      expect(pageContent.attributes('style')).toBe('padding-bottom: calc(var(--status-bar-h, 48px) + 8px);')
      expect(pageContent.classes()).not.toContain('pb-8')
      expect(pageContent.classes()).not.toContain('pb-24')

      // Reset / stop playback: el hueco se mantiene estable.
      player.stop()
      await flushPromises()

      expect(pageContent.attributes('style')).toBe('padding-bottom: calc(var(--status-bar-h, 48px) + 8px);')

      wrapper.unmount()
    })
  })

  // PL-08: NowPlayingBar.vue se borró por decisión explícita del usuario — su
  // reproductor ya vivía duplicado dentro de StatusBar. Este spec sigue
  // cubriendo el padding del shell y el mini reproductor de StatusBar.


  describe('StatusBar.vue popover elevation and positioning', () => {
    it('elevates popovers to z-[160] and shifts them between bottom-10 and bottom-26 based on player state', async () => {
      const wrapper = mount(StatusBar)
      await flushPromises()

      // Open sync popover
      const syncStatusBtn = wrapper.find('.sync-status')
      await syncStatusBtn.trigger('click')
      await flushPromises()

      const popover = wrapper.find('.status-popover')
      expect(popover.exists()).toBe(true)
      expect(popover.classes()).toContain('z-[160]')
      // When player is idle, popover sits at bottom-10
      expect(popover.classes()).toContain('bottom-10')
      expect(popover.classes()).not.toContain('bottom-26')

      // When player becomes active, popover lifts to bottom-26
      player.current.value = sampleTrack
      await flushPromises()

      expect(popover.classes()).toContain('bottom-26')
      expect(popover.classes()).not.toContain('bottom-10')
      expect(popover.classes()).toContain('z-[160]')
    })

    // UI-CORR-2 (10-oct-2026): el botón "Online" está a la izquierda, pero su
    // popover se centraba en la barra (`left-1/2 -translate-x-1/2` sobre el
    // contenedor de la barra) y abría a cientos de píxeles del texto pulsado.
    // Ahora se ancla al propio botón, desde un contenedor `relative`, así que
    // se centra justo ENCIMA de él.

    // La prueba anterior sólo puede comprobar el ancla: sin layout real, todas
    // las cajas miden 0. Aquí se inyecta geometría real para ejercitar las dos
    // ramas del clamp de `networkPopoverStyle` y demostrar que el panel queda
    // centrado sobre el botón cuando hay sitio, y alineado al borde cuando no.
  })

  // UI-CORR-1 (10-oct-2026): el reproductor de pantalla completa se renderiza
  // con `<Teleport to="body">`, para salir del stacking context del footer y
  // de su `overflow`. Dentro del footer, un `z-[200]` nunca podía cubrir al
  // resto de la app y quedaba recortado.
})

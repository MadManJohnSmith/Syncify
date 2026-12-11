/**
 * #799 — el botón «Now Playing» de la barra lateral enseña carátula, título y
 * artista de lo que suena (truncados); colapsado, solo la carátula; sin
 * reproducción conserva el estado de siempre.
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import NowPlayingNavButton from '@/components/player/NowPlayingNavButton.vue'

const track = {
  id: 101,
  title: 'A very long track title that must be truncated by the sidebar width',
  artist: 'The Weeknd',
  album: 'Starboy',
  coverUrl: 'https://example.com/cover.jpg',
}

describe('NowPlayingNavButton (#799)', () => {
  it('sin reproducción muestra el icono y el texto «Now Playing»', () => {
    const wrapper = mount(NowPlayingNavButton, { props: { track: null, collapsed: false } })

    expect(wrapper.text()).toContain('Now Playing')
    expect(wrapper.find('[data-testid="nav-now-playing-cover"]').exists()).toBe(false)
    expect(wrapper.find('.material-symbols-outlined').text()).toBe('album')
    expect(wrapper.attributes('title')).toBe('Now Playing')
  })

  it('sin reproducción y barra colapsada solo queda el icono', () => {
    const wrapper = mount(NowPlayingNavButton, { props: { track: null, collapsed: true } })

    expect(wrapper.text()).not.toContain('Now Playing')
    expect(wrapper.find('.material-symbols-outlined').exists()).toBe(true)
  })

  it('con pista muestra carátula, título y artista truncables', () => {
    const wrapper = mount(NowPlayingNavButton, { props: { track, collapsed: false } })

    expect(wrapper.find('[data-testid="nav-now-playing-cover"]').exists()).toBe(true)
    const title = wrapper.find('[data-testid="nav-now-playing-title"]')
    const artist = wrapper.find('[data-testid="nav-now-playing-artist"]')
    expect(title.text()).toBe(track.title)
    expect(artist.text()).toBe('The Weeknd')
    expect(title.classes()).toContain('truncate')
    expect(artist.classes()).toContain('truncate')
    expect(wrapper.attributes('title')).toContain('The Weeknd')
  })

  it('con pista y barra colapsada solo muestra la carátula', () => {
    const wrapper = mount(NowPlayingNavButton, { props: { track, collapsed: true } })

    expect(wrapper.find('[data-testid="nav-now-playing-cover"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="nav-now-playing-info"]').exists()).toBe(false)
    expect(wrapper.text()).toBe('')
    // El nombre sigue accesible por el tooltip y el aria-label.
    expect(wrapper.attributes('aria-label')).toContain(track.title)
  })

  it('al pulsarlo pide abrir el reproductor', async () => {
    const wrapper = mount(NowPlayingNavButton, { props: { track, collapsed: false } })

    await wrapper.trigger('click')

    expect(wrapper.emitted('open')).toHaveLength(1)
  })
})

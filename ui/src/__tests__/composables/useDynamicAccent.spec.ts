// (a) With the "dynamic cover color" toggle on, the accent variables are applied
// in every theme (the 4 default ones and the service ones); off, they are removed.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { THEMES, useTheme, type ThemeId } from '@/composables/useTheme'
import { coverColor, setCoverColor, startDynamicAccent } from '@/composables/useDynamicAccent'
import { computeDynamicAccent } from '@/utils/dynamicAccent'
import {
  applyTintFromCover,
  clearCoverCache,
  COVER_CACHE_TTL_MS,
  COVER_LOAD_TIMEOUT_MS,
  dominantCoverColor,
  resetTint,
} from '@/composables/useTint'
import { resetMocks } from '../setup'

const VARS = ['--accent', '--accent-hover', '--accent-soft', '--on-accent'] as const
const COVER = { r: 230, g: 20, b: 40 }

function inline(name: string) {
  return document.documentElement.style.getPropertyValue(name)
}

describe('useDynamicAccent (#791)', () => {
  let stop: () => void

  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    const { setDynamicCover, setTheme } = useTheme()
    setDynamicCover(false)
    setTheme('tinta')
    setCoverColor(null)
    stop = startDynamicAccent()
  })

  afterEach(() => {
    stop()
    setCoverColor(null)
  })

  it.each(THEMES.map((t) => [t.id, t.id] as const))('%s: toggle on applies the accent of the cover; off removes it', (_label, id) => {
    const { setTheme, setDynamicCover } = useTheme()
    setTheme(id as ThemeId)
    setCoverColor(COVER)

    // Off: the theme keeps its own tokens (no inline override).
    for (const v of VARS) expect(inline(v), `${id} ${v} with toggle off`).toBe('')

    setDynamicCover(true)
    const expected = computeDynamicAccent(id, COVER)!
    expect(inline('--accent')).toBe(expected.accent)
    expect(inline('--accent-hover')).toBe(expected.accentHover)
    expect(inline('--accent-soft')).toBe(expected.accentSoft)
    expect(inline('--on-accent')).toBe(expected.onAccent)
    expect(inline('--accent')).toMatch(/^#[0-9a-f]{6}$/)

    setDynamicCover(false)
    for (const v of VARS) expect(inline(v), `${id} ${v} after turning it off`).toBe('')
  })

  it('follows theme changes and cover changes while the toggle is on', () => {
    const { setTheme, setDynamicCover } = useTheme()
    const yellow = { r: 255, g: 230, b: 0 }
    setDynamicCover(true)
    setCoverColor(yellow)
    const inInk = inline('--accent')
    setTheme('riso')
    expect(inline('--accent')).toBe(computeDynamicAccent('riso', yellow)!.accent)
    expect(inline('--accent')).not.toBe(inInk)
    setCoverColor({ r: 0, g: 200, b: 60 })
    expect(inline('--accent')).toBe(computeDynamicAccent('riso', { r: 0, g: 200, b: 60 })!.accent)
  })

  it('without a cover, or with a cover without color, the theme keeps its accent', () => {
    const { setTheme, setDynamicCover } = useTheme()
    setTheme('consola')
    setDynamicCover(true)
    expect(inline('--accent')).toBe('')
    setCoverColor({ r: 255, g: 255, b: 255 })
    expect(inline('--accent')).toBe('')
    setCoverColor(COVER)
    expect(inline('--accent')).not.toBe('')
    setCoverColor(null)
    expect(inline('--accent')).toBe('')
    expect(coverColor.value).toBeNull()
  })

  it('stopping clears the overrides', () => {
    const { setDynamicCover } = useTheme()
    setDynamicCover(true)
    setCoverColor(COVER)
    expect(inline('--accent')).not.toBe('')
    stop()
    expect(inline('--accent')).toBe('')
    stop = startDynamicAccent()
  })
})

// #824: por qué el color dinámico no llegaba a la interfaz en algunos álbumes.
// Cada caso termina en un color extraído o en el acento del tema; jamás en el
// color de la pista anterior.
describe('useDynamicAccent: extracción del color de la carátula (#824)', () => {
  type Behavior = {
    /** Cómo responde el `<img>` o `<video>` cuando se le da esa `src`. */
    load?: 'ok' | 'error' | 'hang'
    /** Píxeles (RGBA 24x24) que devuelve el canvas. */
    pixels?: number[]
    /** El canvas queda contaminado y `getImageData` lanza SecurityError. */
    taints?: boolean
  }

  let behaviors: Record<string, Behavior>
  let fetches: string[]
  let fetchImpl: (url: string) => Promise<Response>
  let warn: ReturnType<typeof vi.spyOn>

  function fill(rgb: [number, number, number], count = 24 * 24): number[] {
    return Array.from({ length: count }, () => [...rgb, 255]).flat()
  }
  const RED = fill([230, 20, 40])
  const GRAY = fill([128, 128, 128])

  class FakeMedia {
    crossOrigin: string | null = null
    onload: (() => void) | null = null
    onerror: (() => void) | null = null
    onloadeddata: (() => void) | null = null
    muted = false
    preload = ''
    private _src = ''
    set src(value: string) {
      this._src = value
      const b = behaviors[value] ?? {}
      if (b.load === 'hang') return
      queueMicrotask(() => {
        if (b.load === 'error') this.onerror?.()
        else {
          this.onload?.()
          this.onloadeddata?.()
        }
      })
    }
    get src() {
      return this._src
    }
  }

  beforeEach(() => {
    resetMocks()
    localStorage.clear()
    behaviors = {}
    fetches = []
    fetchImpl = async () => {
      throw new Error('no network')
    }
    warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    vi.spyOn(console, 'debug').mockImplementation(() => {})
    clearCoverCache()
    resetTint()
    const { setDynamicCover, setTheme } = useTheme()
    setTheme('tinta')
    setDynamicCover(true)
    vi.stubGlobal('Image', FakeMedia)
    vi.stubGlobal('fetch', (url: string) => {
      fetches.push(url)
      return fetchImpl(url)
    })
    URL.createObjectURL = vi.fn(() => 'blob:cover-1')
    URL.revokeObjectURL = vi.fn()
    const realCreate = document.createElement.bind(document)
    vi.spyOn(document, 'createElement').mockImplementation(((tag: string) => {
      if (tag === 'video') return new FakeMedia() as unknown as HTMLVideoElement
      if (tag === 'canvas') {
        let drawn: FakeMedia | null = null
        return {
          width: 0,
          height: 0,
          getContext: () => ({
            drawImage: (img: FakeMedia) => {
              drawn = img
            },
            getImageData: () => {
              const b = behaviors[drawn?.src ?? ''] ?? {}
              if (b.taints) throw new DOMException('tainted', 'SecurityError')
              return { data: new Uint8ClampedArray(b.pixels ?? GRAY) }
            },
          }),
        } as unknown as HTMLCanvasElement
      }
      return realCreate(tag)
    }) as typeof document.createElement)
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
    resetTint()
  })

  let stop: () => void
  beforeEach(() => {
    setCoverColor(null)
    stop = startDynamicAccent()
  })
  afterEach(() => stop())

  const accentOf = (rgb: { r: number; g: number; b: number }) => computeDynamicAccent('tinta', rgb)!.accent

  it('imagen cargada y legible: el acento sale de su color dominante', async () => {
    behaviors['https://cdn/a.jpg'] = { pixels: RED }
    await applyTintFromCover('https://cdn/a.jpg')
    expect(inline('--accent')).toBe(accentOf({ r: 230, g: 20, b: 40 }))
  })

  it('carátula local con ruta asset: que el <img> rechaza: se lee por fetch + blob', async () => {
    const asset = 'asset://localhost/music/Album/cover.jpg'
    behaviors[asset] = { load: 'error' }
    behaviors['blob:cover-1'] = { pixels: RED }
    fetchImpl = async () => new Response(new Blob(['x'], { type: 'image/jpeg' }))
    await applyTintFromCover(asset)
    expect(fetches).toEqual([asset])
    expect(inline('--accent')).toBe(accentOf({ r: 230, g: 20, b: 40 }))
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:cover-1')
  })

  it('remota sin CORS (canvas contaminado, fetch bloqueado): acento del tema, no el anterior', async () => {
    const withColor = 'https://cdn/with-color.jpg'
    behaviors[withColor] = { pixels: RED }
    await applyTintFromCover(withColor)
    expect(inline('--accent')).not.toBe('')

    const noCors = 'https://cdn/no-cors.jpg'
    behaviors[noCors] = { taints: true }
    await applyTintFromCover(noCors)
    expect(inline('--accent')).toBe('')
    expect(warn).toHaveBeenCalled()
  })

  it('remota sin CORS pero con fetch permitido: se recupera por blob', async () => {
    const url = 'https://cdn/recoverable.jpg'
    behaviors[url] = { taints: true }
    behaviors['blob:cover-1'] = { pixels: RED }
    fetchImpl = async () => new Response(new Blob(['x']))
    await applyTintFromCover(url)
    expect(inline('--accent')).toBe(accentOf({ r: 230, g: 20, b: 40 }))
  })

  it('carátula en vídeo/animada: se lee su primer fotograma', async () => {
    const url = 'asset://localhost/music/Album/animated_cover.mp4'
    behaviors[url] = { pixels: RED }
    await applyTintFromCover(url)
    expect(inline('--accent')).toBe(accentOf({ r: 230, g: 20, b: 40 }))
  })

  it('imagen que aún no ha cargado: mientras tanto no queda el color de la pista anterior', async () => {
    behaviors['https://cdn/a.jpg'] = { pixels: RED }
    await applyTintFromCover('https://cdn/a.jpg')
    expect(inline('--accent')).not.toBe('')

    vi.useFakeTimers()
    behaviors['https://cdn/slow.jpg'] = { load: 'hang' }
    const pending = applyTintFromCover('https://cdn/slow.jpg')
    // La carga sigue en curso: el acento del tema, no el de la carátula anterior.
    expect(inline('--accent')).toBe('')
    await vi.advanceTimersByTimeAsync(COVER_LOAD_TIMEOUT_MS * 2 + 10)
    await pending
  })

  it('una carga que nunca termina acaba en fallback explícito por tiempo', async () => {
    vi.useFakeTimers()
    const url = 'https://cdn/never.jpg'
    behaviors[url] = { load: 'hang' }
    const pending = applyTintFromCover(url)
    await vi.advanceTimersByTimeAsync(COVER_LOAD_TIMEOUT_MS * 2 + 10)
    await pending
    expect(inline('--accent')).toBe('')
    expect(warn).toHaveBeenCalled()
  })

  it('carátula casi monocroma: se descarta y queda el acento del tema', async () => {
    behaviors['https://cdn/gray.jpg'] = { pixels: GRAY }
    await applyTintFromCover('https://cdn/gray.jpg')
    expect(inline('--accent')).toBe('')
  })

  it('una carátula con colores opuestos conserva el dominante en vez de promediar a gris', () => {
    const mostlyRed = [...fill([230, 20, 40], 400), ...fill([20, 230, 210], 176)]
    const { color } = dominantCoverColor(mostlyRed)
    expect(color).not.toBeNull()
    expect(color!.r).toBeGreaterThan(200)
    expect(color!.g).toBeLessThan(60)
    // 50/50: el promedio ingenuo sería gris; el dominante sigue teniendo color.
    const half = [...fill([230, 20, 40], 288), ...fill([20, 230, 210], 288)]
    expect(dominantCoverColor(half).color).not.toBeNull()
  })

  it('un fallo no se cachea: el segundo intento con la misma carátula vuelve a leerla', async () => {
    const url = 'https://cdn/flaky.jpg'
    behaviors[url] = { load: 'error' }
    await applyTintFromCover(url)
    expect(inline('--accent')).toBe('')

    behaviors[url] = { pixels: RED }
    await applyTintFromCover(url)
    expect(inline('--accent')).toBe(accentOf({ r: 230, g: 20, b: 40 }))
  })

  it('la caché por carátula caduca: una carátula reemplazada no conserva el color viejo', async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    const url = 'asset://localhost/music/Album/cover.jpg'
    behaviors[url] = { pixels: RED }
    await applyTintFromCover(url)
    const first = inline('--accent')

    resetTint()
    behaviors[url] = { pixels: fill([20, 80, 230]) }
    await applyTintFromCover(url)
    expect(inline('--accent')).toBe(first) // aún en caché

    resetTint()
    vi.setSystemTime(Date.now() + COVER_CACHE_TTL_MS + 1)
    await applyTintFromCover(url)
    expect(inline('--accent')).toBe(accentOf({ r: 20, g: 80, b: 230 }))
  })

  it('sin carátula: acento del tema', async () => {
    behaviors['https://cdn/a.jpg'] = { pixels: RED }
    await applyTintFromCover('https://cdn/a.jpg')
    await applyTintFromCover(null)
    expect(inline('--accent')).toBe('')
  })
})

/**
 * #753: en la ruta de pintado por CPU (cairo) cada `box-shadow` con desenfoque
 * se rasteriza en software en cada scroll. Medido sobre la app real con Downloads
 * y Ajustes → Backup: 138 ms por paso de scroll con las sombras de Tailwind y
 * 17 ms sin ellas. `render-lite` debe quitarlas sin tocar los anillos de foco.
 */
import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

const css = readFileSync(resolve(__dirname, '../main.css'), 'utf8')

/** Cuerpos de las reglas cuyo selector empieza por `html.render-lite`. */
function renderLiteRules(): Array<{ selector: string; body: string }> {
  const rules: Array<{ selector: string; body: string }> = []
  const re = /([^{}]*html\.render-lite[^{}]*)\{([^}]*)\}/g
  for (const m of css.matchAll(re)) rules.push({ selector: m[1].trim(), body: m[2] })
  return rules
}

describe('render-lite: sombras proyectadas', () => {
  it('anula --tw-shadow en todos los elementos con !important', () => {
    const rule = renderLiteRules().find(
      (r) => /html\.render-lite\s*\*/.test(r.selector) && /--tw-shadow\s*:\s*0 0 #0000\s*!important/.test(r.body),
    )
    expect(rule, 'falta la regla html.render-lite * { --tw-shadow: 0 0 #0000 !important }').toBeTruthy()
  })

  it('no toca los anillos de foco (--tw-ring-shadow)', () => {
    const touched = renderLiteRules().some((r) => /--tw-ring|box-shadow/.test(r.body))
    expect(touched).toBe(false)
  })
})

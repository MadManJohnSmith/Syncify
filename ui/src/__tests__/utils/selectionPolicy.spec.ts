// #749: política de selección de texto (styles/selection.css).
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'

let style: HTMLStyleElement

beforeAll(() => {
  style = document.createElement('style')
  style.textContent = readFileSync(resolve(__dirname, '../../styles/selection.css'), 'utf8')
  document.head.appendChild(style)
  document.body.innerHTML = `
    <button id="button">Download</button>
    <div class="track-row" id="row">Title</div>
    <h1 class="select-text" id="title">Album</h1>
    <p class="font-mono" id="path">/music/a.flac</p>
    <p class="text-error" id="error">boom</p>
    <input id="field">
    <div class="select-text"><button id="nested">Retry</button></div>
  `
})
afterAll(() => {
  style.remove()
  document.body.innerHTML = ''
})

const userSelect = (id: string) =>
  getComputedStyle(document.getElementById(id) ?? document.body).userSelect

describe('selección de texto (#749)', () => {
  it('por defecto no se selecciona nada', () => {
    expect(getComputedStyle(document.body).userSelect).toBe('none')
  })
  it.each(['title', 'path', 'error', 'field'])('%s se puede copiar', id => {
    expect(userSelect(id)).toBe('text')
  })
  it.each(['button', 'nested'])('%s no se selecciona', id => {
    expect(userSelect(id)).toBe('none')
  })
  it('main.ts carga la política', () => {
    expect(readFileSync(resolve(__dirname, '../../main.ts'), 'utf8')).toContain("import './styles/selection.css'")
  })
})

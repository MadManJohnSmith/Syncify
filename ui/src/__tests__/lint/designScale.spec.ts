import { describe, expect, it } from 'vitest'
import { Linter } from 'eslint'
import vueParser from 'vue-eslint-parser'
// @ts-expect-error plugin local en JS plano, sin declaraciones de tipos
import syncifyLocal from '../../../eslint-local/index.js'

// Contrato de syncify/design-scale: si deja de detectar, las pantallas
// rediseñadas pueden salirse de la escala de Tinta sin que el lint lo note.
function lint(template: string): string[] {
  const linter = new Linter({ configType: 'flat' })
  const messages = linter.verify(`<template>${template}</template>`, [
    {
      files: ['**/*.vue'],
      languageOptions: { parser: vueParser },
      plugins: { syncify: syncifyLocal },
      rules: { 'syncify/design-scale': 'error' },
    },
  ], 'Case.vue')
  return messages.map((m) => m.message)
}

describe('syncify/design-scale', () => {
  it('acepta clases dentro de la escala', () => {
    expect(lint('<button class="h-8 px-3 gap-2 rounded-md text-xs text-ink-2 bg-surface">Ir</button>')).toEqual([])
    expect(lint('<div class="p-4 rounded-lg"><span class="text-label-sm text-ink-3">12:04</span></div>')).toEqual([])
  })

  it('rechaza colores sueltos', () => {
    expect(lint('<div class="bg-[#123456]"></div>')).toHaveLength(1)
    expect(lint('<div class="text-[rgb(1,2,3)]"></div>')).toHaveLength(1)
  })

  it('rechaza espaciado fuera de la escala', () => {
    expect(lint('<div class="gap-1.5"></div>')).toHaveLength(1)
    expect(lint('<div class="px-[6px]"></div>')).toHaveLength(1)
    expect(lint('<div class="px-[18px]"></div>')).toHaveLength(1)
  })

  it('acepta los pasos de 10 y 14px del Master Skeleton', () => {
    expect(lint('<div class="gap-2.5 px-3.5 py-[10px] mt-[14px]"></div>')).toEqual([])
  })

  it('rechaza radios fuera de 4, 8 y 12px', () => {
    expect(lint('<div class="rounded-[11px]"></div>')).toHaveLength(1)
    expect(lint('<div class="rounded-full rounded-[8px]"></div>')).toEqual([])
  })

  it('rechaza texto clicable de menos de 12px', () => {
    expect(lint('<button class="text-[11px]">Más</button>')).toHaveLength(1)
    expect(lint('<a class="text-label-md">Ver</a>')).toHaveLength(1)
  })

  it('rechaza áreas clicables de menos de 32px', () => {
    expect(lint('<button class="w-6 h-6">x</button>')).toHaveLength(1)
    expect(lint('<button class="h-7 target-min">x</button>')).toEqual([])
    expect(lint('<div @click="go" class="size-5"></div>')).toHaveLength(1)
  })

  it('rechaza texto atenuado con opacidad', () => {
    expect(lint('<p class="text-ink/60">hola</p>')).toHaveLength(1)
    expect(lint('<p class="opacity-50">hola</p>')).toHaveLength(1)
    expect(lint('<button class="opacity-100 disabled:opacity-40">ok</button>')).toEqual([])
  })

  it('lee :class con cadenas y objetos', () => {
    expect(lint(`<button :class="['h-6', { 'text-[10px]': on }]">x</button>`)).toHaveLength(2)
  })

  it('rechaza variantes dark:', () => {
    expect(lint('<div class="dark:bg-surface"></div>')).toHaveLength(1)
    expect(lint('<div class="hover:dark:text-ink"></div>')).toHaveLength(1)
  })

  it('rechaza paletas crudas de Tailwind y permite tokens semánticos', () => {
    expect(lint('<div class="bg-slate-900"></div>')).toHaveLength(1)
    expect(lint('<span class="text-gray-400">hola</span>')).toHaveLength(1)
    expect(lint('<span class="text-white">hola</span>')).toHaveLength(1)
    expect(lint('<div class="bg-black/50"></div>')).toHaveLength(1)
    expect(lint('<div class="bg-surface text-ink-2 border-line bg-accent text-on-accent"></div>')).toEqual([])
  })

  it('rechaza alias legacy', () => {
    expect(lint('<div class="bg-surface-dark"></div>')).toHaveLength(1)
    expect(lint('<div class="border-border-dark"></div>')).toHaveLength(1)
    expect(lint('<span class="text-text-secondary">hola</span>')).toHaveLength(1)
    expect(lint('<div class="bg-primary"></div>')).toHaveLength(1)
  })

  it('cubre familias direccionales/shadow/ring-offset/fill y modificadores important', () => {
    expect(lint('<div class="border-t-red-500 shadow-black/50 ring-offset-slate-900"></div>')).toHaveLength(3)
    expect(lint('<svg class="fill-primary"></svg>')).toHaveLength(1)
    expect(lint('<div class="bg-red-500! !bg-red-500 bg-primary!"></div>')).toHaveLength(3)
    expect(lint('<div class="border-t-line bg-surface!"><svg class="fill-accent"></svg></div>')).toEqual([])
  })
})

describe('syncify/no-pixel-font-size', () => {
  function lintPxFont(template: string) {
    const linter = new Linter({ configType: 'flat' })
    return linter.verify(`<template>${template}</template>`, [
      {
        files: ['**/*.vue'],
        languageOptions: { parser: vueParser },
        plugins: { syncify: syncifyLocal },
        rules: { 'syncify/no-pixel-font-size': 'warn' },
      },
    ], 'Case.vue')
  }

  it('advierte sobre utilidades text-[Npx] estáticas, con variantes y en :class', () => {
    const res = lintPxFont(`<div class="text-[12px] sm:text-[14px]" :class="['text-[11.5px]', { 'text-[10px]': on }]"></div>`)
    expect(res).toHaveLength(4)
    expect(res.every((m) => m.severity === 1 && m.ruleId === 'syncify/no-pixel-font-size')).toBe(true)
  })

  it('permite rem, tokens de tipografía, escalas de Tailwind y colores arbitrarios', () => {
    expect(lintPxFont('<div class="text-[0.75rem] text-xs text-body-sm text-headline text-ink-2 text-[#fff]"></div>')).toEqual([])
  })
})

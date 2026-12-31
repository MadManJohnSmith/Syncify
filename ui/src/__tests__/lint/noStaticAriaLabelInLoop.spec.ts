import { describe, expect, it } from 'vitest'
import { Linter } from 'eslint'
import vueParser from 'vue-eslint-parser'
// @ts-expect-error local JS plugin without TypeScript declarations
import syncifyLocal from '../../../eslint-local/index.js'

function lint(template: string): string[] {
  const linter = new Linter({ configType: 'flat' })
  const messages = linter.verify(
    `<template>${template}</template>`,
    [
      {
        files: ['**/*.vue'],
        languageOptions: { parser: vueParser },
        plugins: { syncify: syncifyLocal },
        rules: { 'syncify/no-static-aria-label-in-loop': 'error' },
      },
    ],
    'LoopCase.vue',
  )
  return messages.map((m) => m.messageId ?? m.message)
}

describe('syncify/no-static-aria-label-in-loop', () => {
  it('accepts dynamic :aria-label bindings inside v-for', () => {
    expect(
      lint(`
        <ul>
          <li v-for="item in items" :key="item.id">
            <button :aria-label="formatActionLabel('Delete', item.name)">Delete</button>
            <a :href="item.url" :aria-label="formatActionLabel('Open', item.name)">Open</a>
            <RouterLink :to="item.to" :aria-label="formatActionLabel('Edit', item.name)">Edit</RouterLink>
            <IconButton :label="formatActionLabel('Remove', item.name)" icon="delete" />
          </li>
        </ul>
      `),
    ).toEqual([])
  })

  it('accepts static aria-label attributes outside v-for loops', () => {
    expect(
      lint(`
        <div>
          <button aria-label="Close modal">X</button>
          <a href="/help" aria-label="Help documentation">Help</a>
          <RouterLink to="/settings" aria-label="Open settings">Settings</RouterLink>
          <IconButton aria-label="Refresh" label="Refresh" icon="refresh" />
        </div>
      `),
    ).toEqual([])
  })

  it('rejects static aria-label on <button>, <a>, <RouterLink>, and <IconButton> inside v-for', () => {
    expect(
      lint(`
        <ul>
          <li v-for="item in items" :key="item.id">
            <button aria-label="Delete">Delete</button>
            <a href="/x" aria-label="Details">Details</a>
            <RouterLink to="/x" aria-label="Edit">Edit</RouterLink>
            <IconButton aria-label="Remove" :label="item.name" icon="delete" />
          </li>
        </ul>
      `),
    ).toEqual([
      'staticAriaLabelInLoop',
      'staticAriaLabelInLoop',
      'staticAriaLabelInLoop',
      'staticAriaLabelInLoop',
    ])
  })

  it('rejects static aria-label when v-for is on the control itself or a wrapper <template>', () => {
    expect(
      lint(`
        <div>
          <button v-for="item in items" :key="item.id" aria-label="Select item">Select</button>
          <template v-for="item in items" :key="item.id">
            <router-link to="/x" aria-label="Open item">Open</router-link>
            <icon-button aria-label="Play item" :label="item.name" icon="play_arrow" />
          </template>
        </div>
      `),
    ).toEqual([
      'staticAriaLabelInLoop',
      'staticAriaLabelInLoop',
      'staticAriaLabelInLoop',
    ])
  })
})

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
        rules: { 'syncify/accessible-table-semantics': 'error' },
      },
    ],
    'TableCase.vue',
  )
  return messages.map((m) => m.messageId ?? m.message)
}

describe('syncify/accessible-table-semantics', () => {
  it('accepts a table with <caption> and scoped <th> headers', () => {
    expect(
      lint(`
        <table>
          <caption class="sr-only">Duplicate tracks</caption>
          <thead>
            <tr>
              <th scope="col">Track</th>
              <th scope="col">Quality</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row">Song A</th>
              <td>FLAC</td>
            </tr>
          </tbody>
        </table>
      `),
    ).toEqual([])
  })

  it('accepts tables named via aria-label, :aria-label, aria-labelledby, or :aria-labelledby', () => {
    expect(
      lint('<table aria-label="History"><thead><tr><th scope="col">Date</th></tr></thead></table>'),
    ).toEqual([])
    expect(
      lint('<table :aria-label="tableTitle"><thead><tr><th scope="col">Date</th></tr></thead></table>'),
    ).toEqual([])
    expect(
      lint('<table aria-labelledby="heading-id"><thead><tr><th scope="col">Date</th></tr></thead></table>'),
    ).toEqual([])
    expect(
      lint('<table :aria-labelledby="headingId"><thead><tr><th scope="col">Date</th></tr></thead></table>'),
    ).toEqual([])
  })

  it('accepts colgroup, rowgroup, and dynamically bound :scope on <th>', () => {
    expect(
      lint(`
        <table aria-label="Grouped">
          <thead><tr><th scope="colgroup">Group</th><th :scope="dynScope">Item</th></tr></thead>
          <tbody><tr><th scope="rowgroup">Row Group</th><td>Value</td></tr></tbody>
        </table>
      `),
    ).toEqual([])
  })

  it('rejects a raw <table> missing caption, aria-label, and aria-labelledby', () => {
    expect(
      lint('<table><thead><tr><th scope="col">Track</th></tr></thead></table>'),
    ).toEqual(['missingTableName'])
  })

  it('rejects a <table> with an empty aria-label or aria-labelledby', () => {
    expect(
      lint('<table aria-label="   "><thead><tr><th scope="col">Track</th></tr></thead></table>'),
    ).toEqual(['missingTableName'])
    expect(
      lint('<table aria-labelledby=""><thead><tr><th scope="col">Track</th></tr></thead></table>'),
    ).toEqual(['missingTableName'])
  })

  it('rejects <th> elements missing scope or using an invalid scope value', () => {
    expect(
      lint('<table aria-label="Items"><thead><tr><th>Name</th><th>Value</th></tr></thead></table>'),
    ).toEqual(['missingThScope', 'missingThScope'])

    expect(
      lint('<table aria-label="Items"><thead><tr><th scope="">Name</th><th scope="column">Value</th></tr></thead></table>'),
    ).toEqual(['missingThScope', 'invalidThScope'])
  })
})

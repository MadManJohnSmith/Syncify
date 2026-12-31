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
        rules: { 'syncify/accessible-form-errors': 'error' },
      },
    ],
    'FormCase.vue',
  )
  return messages.map((m) => m.messageId ?? m.message)
}

describe('syncify/accessible-form-errors', () => {
  it('accepts inputs wired with useFieldError and role="alert" elements with stable ids', () => {
    expect(
      lint(`
        <div>
          <label for="rate-limit-delay">Delay</label>
          <input
            id="rate-limit-delay"
            type="number"
            :aria-invalid="field.ariaInvalid.value"
            :aria-describedby="field.describedBy.value"
          />
          <div aria-live="assertive" aria-atomic="true">
            <p v-if="error" :id="field.errorId.value" role="alert">{{ error }}</p>
          </div>
        </div>
      `),
    ).toEqual([])
  })

  it('accepts persistent role="alert" aria-live wrappers whose child alert element declares an id', () => {
    expect(
      lint(`
        <div>
          <input id="split-value" :aria-invalid="field.ariaInvalid.value" :aria-describedby="field.describedBy.value" />
          <div role="alert" aria-live="assertive" aria-atomic="true">
            <p v-if="error" :id="field.errorId.value">{{ error }}</p>
          </div>
        </div>
      `),
    ).toEqual([])
  })

  it('accepts non-form status alerts, sr-only announcers, and interactive recovery banners', () => {
    expect(
      lint(`
        <div>
          <div class="sr-only" role="alert" aria-live="assertive">{{ announcement }}</div>
          <div v-if="loadError" role="alert">
            <p>{{ loadError }}</p>
            <button type="button" @click="retry">Retry</button>
          </div>
          <section>
            <button type="button" @click="run">Run</button>
            <p v-if="actionError" role="alert">{{ actionError }}</p>
          </section>
        </div>
      `),
    ).toEqual([])
  })

  it('rejects an inline role="alert" error near a form control when it omits id', () => {
    expect(
      lint(`
        <div>
          <label for="delay">Delay</label>
          <input id="delay" type="number" />
          <p v-if="delayError" role="alert">{{ delayError }}</p>
        </div>
      `),
    ).toEqual(['missingAlertId'])
  })

  it('rejects an inline role="alert" error inside a persistent aria-live wrapper or <form> when it omits id', () => {
    expect(
      lint(`
        <div>
          <input id="redirect" type="text" />
          <div aria-live="assertive" aria-atomic="true">
            <p v-if="redirectError" role="alert">{{ redirectError }}</p>
          </div>
        </div>
      `),
    ).toEqual(['missingAlertId'])

    expect(
      lint(`
        <form>
          <p v-if="formError" role="alert">{{ formError }}</p>
        </form>
      `),
    ).toEqual(['missingAlertId'])
  })

  it('rejects an inline role="alert" with an empty static id', () => {
    expect(
      lint(`
        <div>
          <input id="token" type="password" />
          <p v-if="tokenError" id="   " role="alert">{{ tokenError }}</p>
        </div>
      `),
    ).toEqual(['missingAlertId'])
  })

  it('rejects <input>, <select>, and <textarea> binding aria-invalid without aria-describedby', () => {
    expect(
      lint(`
        <div>
          <input :aria-invalid="Boolean(err)" />
          <select aria-invalid="true"><option>A</option></select>
          <textarea :aria-invalid="hasErr" aria-describedby="   "></textarea>
        </div>
      `),
    ).toEqual(['missingDescribedBy', 'missingDescribedBy', 'missingDescribedBy'])
  })
})

import { describe, expect, it } from 'vitest'
// @ts-expect-error script Node en ESM plano, sin declaraciones de tipos
import { RULE_WARNING_FLOORS, UNKNOWN_RULE_ID, evaluateRatchetResults } from '../../../scripts/eslint-ratchet.mjs'

interface MockLintMessage {
  ruleId?: string | null
  severity: 1 | 2
}

interface MockLintResult {
  errorCount: number
  messages: MockLintMessage[]
}

function makeWarnings(ruleId: string | null | undefined, count: number): MockLintMessage[] {
  return Array.from({ length: count }, () => ({ ruleId, severity: 1 as const }))
}

function makeResults(
  warningsByRule: Array<[string | null | undefined, number]>,
  errorCount = 0,
): MockLintResult[] {
  const messages: MockLintMessage[] = []
  for (const [ruleId, count] of warningsByRule) {
    messages.push(...makeWarnings(ruleId, count))
  }
  for (let i = 0; i < errorCount; i += 1) {
    messages.push({ ruleId: 'no-unreachable', severity: 2 })
  }
  return [{ errorCount, messages }]
}

describe('eslint-ratchet per-rule floors', () => {
  // Dos reglas de ejemplo: la lógica por regla no depende de cuántas queden en `warn`.
  const floors = {
    '@typescript-eslint/no-explicit-any': 379,
    '@typescript-eslint/no-unused-vars': 291,
  }

  it('tracks the expected baseline floors of warning rules', () => {
    expect(RULE_WARNING_FLOORS).toEqual({
      '@typescript-eslint/no-explicit-any': 375,
      'syncify/no-pixel-font-size': 560,
    })
  })

  it('passes when all tracked rules match their floors exactly with 0 errors', () => {
    const results = makeResults([
      ['@typescript-eslint/no-explicit-any', 379],
      ['@typescript-eslint/no-unused-vars', 291],
    ])

    const evaluation = evaluateRatchetResults(results, floors)

    expect(evaluation.passed).toBe(true)
    expect(evaluation.errorCount).toBe(0)
    expect(evaluation.warningCount).toBe(670)
    expect(evaluation.exceeded).toEqual([])
    expect(evaluation.stale).toEqual([])
    expect(evaluation.unlisted).toEqual([])
    expect(evaluation.message).toContain('ESLint ratchet passed: 0 errors, 670 warnings')
    expect(evaluation.message).toContain('@typescript-eslint/no-explicit-any: 379 (floor: 379)')
    expect(evaluation.message).toContain('@typescript-eslint/no-unused-vars: 291 (floor: 291)')
  })

  it('fails when any ESLint error is present even if warnings match floors', () => {
    const results = makeResults(
      [
        ['@typescript-eslint/no-explicit-any', 379],
        ['@typescript-eslint/no-unused-vars', 291],
      ],
      2,
    )

    const evaluation = evaluateRatchetResults(results, floors)

    expect(evaluation.passed).toBe(false)
    expect(evaluation.errorCount).toBe(2)
    expect(evaluation.warningCount).toBe(670)
    expect(evaluation.exceeded).toEqual([])
    expect(evaluation.stale).toEqual([])
    expect(evaluation.unlisted).toEqual([])
    expect(evaluation.message).toContain('ESLint ratchet failed: 2 error(s), 670 warning(s).')
    expect(evaluation.message).toContain('2 error(s) found')
  })

  it('fails when a single tracked rule exceeds its floor', () => {
    const results = makeResults([
      ['@typescript-eslint/no-explicit-any', 380],
      ['@typescript-eslint/no-unused-vars', 291],
    ])

    const evaluation = evaluateRatchetResults(results, floors)

    expect(evaluation.passed).toBe(false)
    expect(evaluation.exceeded).toEqual([
      {
        ruleId: '@typescript-eslint/no-explicit-any',
        actual: 380,
        floor: 379,
        delta: 1,
      },
    ])
    expect(evaluation.stale).toEqual([])
    expect(evaluation.unlisted).toEqual([])
    expect(evaluation.message).toContain('@typescript-eslint/no-explicit-any: 380 > 379 (+1)')
    expect(evaluation.message).toContain('Fix the new warning(s) instead of raising the floor')
  })

  it('blocks cross-rule substitution when one rule rises by 1 and another drops by 1', () => {
    const results = makeResults([
      ['@typescript-eslint/no-explicit-any', 380],
      ['@typescript-eslint/no-unused-vars', 290],
    ])

    const evaluation = evaluateRatchetResults(results, floors)

    expect(evaluation.passed).toBe(false)
    expect(evaluation.warningCount).toBe(670)
    expect(evaluation.exceeded).toEqual([
      {
        ruleId: '@typescript-eslint/no-explicit-any',
        actual: 380,
        floor: 379,
        delta: 1,
      },
    ])
    expect(evaluation.stale).toEqual([
      {
        ruleId: '@typescript-eslint/no-unused-vars',
        actual: 290,
        floor: 291,
        slack: 1,
      },
    ])
    expect(evaluation.message).toContain('@typescript-eslint/no-explicit-any: 380 > 379 (+1)')
    expect(evaluation.message).toContain('@typescript-eslint/no-unused-vars: 290 < 291 (-1)')
  })

  it('fails on a stale floor and instructs lowering only that rule floor', () => {
    const results = makeResults([
      ['@typescript-eslint/no-explicit-any', 379],
      ['@typescript-eslint/no-unused-vars', 288],
    ])

    const evaluation = evaluateRatchetResults(results, floors)

    expect(evaluation.passed).toBe(false)
    expect(evaluation.exceeded).toEqual([])
    expect(evaluation.stale).toEqual([
      {
        ruleId: '@typescript-eslint/no-unused-vars',
        actual: 288,
        floor: 291,
        slack: 3,
      },
    ])
    expect(evaluation.message).toContain('@typescript-eslint/no-unused-vars: 288 < 291 (-3)')
    expect(evaluation.message).toContain(
      "Lower RULE_WARNING_FLOORS['@typescript-eslint/no-unused-vars'] in ui/scripts/eslint-ratchet.mjs to 288",
    )
  })

  it('fails closed when an unlisted ESLint rule produces warnings', () => {
    const results = makeResults([
      ['@typescript-eslint/no-explicit-any', 379],
      ['@typescript-eslint/no-unused-vars', 291],
      ['no-console', 2],
    ])

    const evaluation = evaluateRatchetResults(results, floors)

    expect(evaluation.passed).toBe(false)
    expect(evaluation.unlisted).toEqual([{ ruleId: 'no-console', actual: 2 }])
    expect(evaluation.message).toContain('unlisted warning rule: no-console: 2 > 0')
    expect(evaluation.message).toContain("promote the rule to 'error' in ui/eslint.config.js")
  })

  it('treats warnings with null or missing ruleId as unlisted under <unknown>', () => {
    const results = makeResults([
      ['@typescript-eslint/no-explicit-any', 379],
      ['@typescript-eslint/no-unused-vars', 291],
      [null, 1],
      [undefined, 1],
    ])

    const evaluation = evaluateRatchetResults(results, floors)

    expect(evaluation.passed).toBe(false)
    expect(evaluation.unlisted).toEqual([{ ruleId: UNKNOWN_RULE_ID, actual: 2 }])
    expect(evaluation.message).toContain(`unlisted warning rule: ${UNKNOWN_RULE_ID}: 2 > 0`)
  })
})

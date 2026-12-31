import { describe, expect, it } from 'vitest'
// @ts-expect-error script Node en ESM plano, sin declaraciones de tipos
import { LINT_SCOPES, RULE_WARNING_FLOORS, UNKNOWN_RULE_ID, classifyLintScope, evaluateRatchetResults } from '../../../scripts/eslint-ratchet.mjs'

interface MockLintMessage {
  ruleId?: string | null
  severity: 1 | 2
}

interface MockLintResult {
  filePath: string
  errorCount: number
  messages: MockLintMessage[]
}

const SCOPE_SAMPLE_PATHS = {
  production: '/repo/ui/src/views/AccountsView.vue',
  test: '/repo/ui/src/composables/__tests__/useLogs.test.ts',
  scripts: '/repo/ui/scripts/measure-downloads-reactivity.mts',
} as const

type LintScope = keyof typeof SCOPE_SAMPLE_PATHS

function makeWarnings(ruleId: string | null | undefined, count: number): MockLintMessage[] {
  return Array.from({ length: count }, () => ({ ruleId, severity: 1 as const }))
}

function makeScopedResults(
  entries: Array<{
    scope?: LintScope
    filePath?: string
    warnings?: Array<[string | null | undefined, number]>
    errorCount?: number
  }>,
): MockLintResult[] {
  return entries.map(({ scope = 'production', filePath, warnings = [], errorCount = 0 }) => {
    const messages: MockLintMessage[] = []
    for (const [ruleId, count] of warnings) {
      messages.push(...makeWarnings(ruleId, count))
    }
    for (let i = 0; i < errorCount; i += 1) {
      messages.push({ ruleId: 'no-unreachable', severity: 2 })
    }
    return {
      filePath: filePath ?? SCOPE_SAMPLE_PATHS[scope],
      errorCount,
      messages,
    }
  })
}

describe('eslint-ratchet scope classification', () => {
  it('exposes the three disjoint lint scopes', () => {
    expect(LINT_SCOPES).toEqual(['production', 'test', 'scripts'])
  })

  it('classifies production, test, and script paths relative to ui/', () => {
    expect(classifyLintScope('/repo/ui/src/views/AccountsView.vue', '/repo/ui')).toBe('production')
    expect(classifyLintScope('src/views/PlaylistView.vue', '/repo/ui')).toBe('production')
    expect(classifyLintScope('ui/src/composables/__tests__/useLogs.test.ts', '/repo/ui')).toBe(
      'test',
    )
    expect(classifyLintScope('/repo/ui/src/__tests__/lint/eslintRatchet.spec.ts', '/repo/ui')).toBe(
      'test',
    )
    expect(classifyLintScope('/repo/ui/src/utils/format.spec.ts', '/repo/ui')).toBe('test')
    expect(classifyLintScope('/repo/ui/src/utils/format.test.mts', '/repo/ui')).toBe('test')
    expect(
      classifyLintScope('/repo/ui/scripts/measure-downloads-reactivity.mts', '/repo/ui'),
    ).toBe('scripts')
    expect(classifyLintScope('/repo/ui/vite.config.ts', '/repo/ui')).toBe('scripts')
    expect(classifyLintScope('/repo/ui/eslint-local/design-scale.js', '/repo/ui')).toBe('scripts')
  })

  it('classifies Windows-style backslash paths into the expected scopes', () => {
    expect(
      classifyLintScope('C:\\repo\\Syncify\\ui\\src\\composables\\__tests__\\useLogs.test.ts'),
    ).toBe('test')
    expect(classifyLintScope('src\\__tests__\\views\\AccountsView.spec.ts')).toBe('test')
    expect(
      classifyLintScope('C:\\repo\\Syncify\\ui\\src\\views\\AccountsView.vue'),
    ).toBe('production')
    expect(
      classifyLintScope('C:\\repo\\Syncify\\ui\\scripts\\measure-downloads-reactivity.mts'),
    ).toBe('scripts')
  })
})

describe('eslint-ratchet per-rule scoped floors', () => {
  const floors = {
    '@typescript-eslint/no-explicit-any': {
      production: 139,
      test: 214,
      scripts: 22,
    },
    '@typescript-eslint/no-unused-vars': {
      production: 10,
      test: 20,
      scripts: 5,
    },
  }

  it('tracks the expected scoped baseline floors of the only rule left in warn', () => {
    expect(RULE_WARNING_FLOORS).toEqual({
      '@typescript-eslint/no-explicit-any': {
        production: 139,
        test: 214,
        scripts: 22,
      },
    })
    const total = Object.values(RULE_WARNING_FLOORS['@typescript-eslint/no-explicit-any']).reduce(
      (sum: number, count: unknown) => sum + Number(count),
      0,
    )
    expect(total).toBe(375)
  })

  it('passes when all tracked rules and scopes match their floors exactly with 0 errors', () => {
    const results = makeScopedResults([
      {
        scope: 'production',
        warnings: [
          ['@typescript-eslint/no-explicit-any', 139],
          ['@typescript-eslint/no-unused-vars', 10],
        ],
      },
      {
        scope: 'test',
        warnings: [
          ['@typescript-eslint/no-explicit-any', 214],
          ['@typescript-eslint/no-unused-vars', 20],
        ],
      },
      {
        scope: 'scripts',
        warnings: [
          ['@typescript-eslint/no-explicit-any', 22],
          ['@typescript-eslint/no-unused-vars', 5],
        ],
      },
    ])

    const evaluation = evaluateRatchetResults(results, floors, '/repo/ui')

    expect(evaluation.passed).toBe(true)
    expect(evaluation.errorCount).toBe(0)
    expect(evaluation.warningCount).toBe(410)
    expect(evaluation.exceeded).toEqual([])
    expect(evaluation.stale).toEqual([])
    expect(evaluation.unlisted).toEqual([])
    expect(evaluation.message).toContain('ESLint ratchet passed: 0 errors, 410 warnings')
    expect(evaluation.message).toContain(
      '@typescript-eslint/no-explicit-any: 375 [production: 139/139, test: 214/214, scripts: 22/22]',
    )
    expect(evaluation.message).toContain(
      '@typescript-eslint/no-unused-vars: 35 [production: 10/10, test: 20/20, scripts: 5/5]',
    )
  })

  it('fails when any ESLint error is present even if scoped warnings match floors', () => {
    const results = makeScopedResults([
      {
        scope: 'production',
        warnings: [['@typescript-eslint/no-explicit-any', 139]],
        errorCount: 2,
      },
      { scope: 'test', warnings: [['@typescript-eslint/no-explicit-any', 214]] },
      { scope: 'scripts', warnings: [['@typescript-eslint/no-explicit-any', 22]] },
    ])

    const evaluation = evaluateRatchetResults(results, RULE_WARNING_FLOORS, '/repo/ui')

    expect(evaluation.passed).toBe(false)
    expect(evaluation.errorCount).toBe(2)
    expect(evaluation.warningCount).toBe(375)
    expect(evaluation.exceeded).toEqual([])
    expect(evaluation.stale).toEqual([])
    expect(evaluation.unlisted).toEqual([])
    expect(evaluation.message).toContain('ESLint ratchet failed: 2 error(s), 375 warning(s).')
    expect(evaluation.message).toContain('2 error(s) found')
    expect(evaluation.message).toContain('npm --prefix ui run lint')
  })

  it('fails when a single scope exceeds its floor and names the scope', () => {
    const results = makeScopedResults([
      { scope: 'production', warnings: [['@typescript-eslint/no-explicit-any', 140]] },
      { scope: 'test', warnings: [['@typescript-eslint/no-explicit-any', 214]] },
      { scope: 'scripts', warnings: [['@typescript-eslint/no-explicit-any', 22]] },
    ])

    const evaluation = evaluateRatchetResults(results, RULE_WARNING_FLOORS, '/repo/ui')

    expect(evaluation.passed).toBe(false)
    expect(evaluation.exceeded).toEqual([
      {
        ruleId: '@typescript-eslint/no-explicit-any',
        scope: 'production',
        actual: 140,
        floor: 139,
        delta: 1,
      },
    ])
    expect(evaluation.stale).toEqual([])
    expect(evaluation.unlisted).toEqual([])
    expect(evaluation.message).toContain(
      'exceeded floor [production]: @typescript-eslint/no-explicit-any: 140 > 139 (+1)',
    )
    expect(evaluation.message).toContain(
      'Fix the new warning(s) in the production scope instead of raising the floor',
    )
    expect(evaluation.message).toContain('npm --prefix ui run lint')
  })

  it('blocks cross-scope substitution when production rises by 1 and test drops by 1', () => {
    const results = makeScopedResults([
      { scope: 'production', warnings: [['@typescript-eslint/no-explicit-any', 140]] },
      { scope: 'test', warnings: [['@typescript-eslint/no-explicit-any', 213]] },
      { scope: 'scripts', warnings: [['@typescript-eslint/no-explicit-any', 22]] },
    ])

    const evaluation = evaluateRatchetResults(results, RULE_WARNING_FLOORS, '/repo/ui')

    expect(evaluation.passed).toBe(false)
    expect(evaluation.warningCount).toBe(375)
    expect(evaluation.exceeded).toEqual([
      {
        ruleId: '@typescript-eslint/no-explicit-any',
        scope: 'production',
        actual: 140,
        floor: 139,
        delta: 1,
      },
    ])
    expect(evaluation.stale).toEqual([
      {
        ruleId: '@typescript-eslint/no-explicit-any',
        scope: 'test',
        actual: 213,
        floor: 214,
        slack: 1,
      },
    ])
    expect(evaluation.message).toContain(
      'exceeded floor [production]: @typescript-eslint/no-explicit-any: 140 > 139 (+1)',
    )
    expect(evaluation.message).toContain(
      'stale floor [test]: @typescript-eslint/no-explicit-any: 213 < 214 (-1)',
    )
  })

  it('fails on a stale floor and instructs lowering only that scope floor and updating AGENTS.md', () => {
    const results = makeScopedResults([
      { scope: 'production', warnings: [['@typescript-eslint/no-explicit-any', 136]] },
      { scope: 'test', warnings: [['@typescript-eslint/no-explicit-any', 214]] },
      { scope: 'scripts', warnings: [['@typescript-eslint/no-explicit-any', 22]] },
    ])

    const evaluation = evaluateRatchetResults(results, RULE_WARNING_FLOORS, '/repo/ui')

    expect(evaluation.passed).toBe(false)
    expect(evaluation.exceeded).toEqual([])
    expect(evaluation.stale).toEqual([
      {
        ruleId: '@typescript-eslint/no-explicit-any',
        scope: 'production',
        actual: 136,
        floor: 139,
        slack: 3,
      },
    ])
    expect(evaluation.message).toContain(
      'stale floor [production]: @typescript-eslint/no-explicit-any: 136 < 139 (-3)',
    )
    expect(evaluation.message).toContain(
      "Lower RULE_WARNING_FLOORS['@typescript-eslint/no-explicit-any'].production in ui/scripts/eslint-ratchet.mjs to 136",
    )
    expect(evaluation.message).toContain('update AGENTS.md')
    expect(evaluation.message).toContain('npm --prefix ui run lint')
  })

  it('fails closed when an unlisted ESLint rule produces warnings', () => {
    const results = makeScopedResults([
      {
        scope: 'production',
        warnings: [
          ['@typescript-eslint/no-explicit-any', 139],
          ['no-console', 2],
        ],
      },
      { scope: 'test', warnings: [['@typescript-eslint/no-explicit-any', 214]] },
      { scope: 'scripts', warnings: [['@typescript-eslint/no-explicit-any', 22]] },
    ])

    const evaluation = evaluateRatchetResults(results, RULE_WARNING_FLOORS, '/repo/ui')

    expect(evaluation.passed).toBe(false)
    expect(evaluation.unlisted).toEqual([
      { ruleId: 'no-console', actual: 2, scopes: ['production'] },
    ])
    expect(evaluation.message).toContain('unlisted warning rule: no-console: 2 > 0')
    expect(evaluation.message).toContain('scopes: production')
    expect(evaluation.message).toContain("promote the rule to 'error' in ui/eslint.config.js")
  })

  it('treats warnings with null or missing ruleId as unlisted under <unknown>', () => {
    const results = makeScopedResults([
      {
        scope: 'production',
        warnings: [
          ['@typescript-eslint/no-explicit-any', 139],
          [null, 1],
        ],
      },
      {
        scope: 'test',
        warnings: [
          ['@typescript-eslint/no-explicit-any', 214],
          [undefined, 1],
        ],
      },
      { scope: 'scripts', warnings: [['@typescript-eslint/no-explicit-any', 22]] },
    ])

    const evaluation = evaluateRatchetResults(results, RULE_WARNING_FLOORS, '/repo/ui')

    expect(evaluation.passed).toBe(false)
    expect(evaluation.unlisted).toEqual([
      { ruleId: UNKNOWN_RULE_ID, actual: 2, scopes: ['production', 'test'] },
    ])
    expect(evaluation.message).toContain(`unlisted warning rule: ${UNKNOWN_RULE_ID}: 2 > 0`)
  })
})

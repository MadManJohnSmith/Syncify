import path from 'node:path'
import process from 'node:process'
import { URL, fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'

// Bidirectional per-rule, per-scope ESLint warning floors for `ui/`.
// Lower a scope's floor in the same PR whenever its warning debt is reduced
// so no unratcheted headroom is left behind, and promote the rule to `error`
// for that scope in `ui/eslint.config.js` once its floor reaches 0.
export const LINT_SCOPES = Object.freeze(['production', 'test', 'scripts'])

export const RULE_WARNING_FLOORS = Object.freeze({
  '@typescript-eslint/no-explicit-any': Object.freeze({
    production: 139,
    test: 214,
    scripts: 22,
  }),
})

export const UNKNOWN_RULE_ID = '<unknown>'

const UI_ROOT = fileURLToPath(new URL('..', import.meta.url))
const TEST_DIR_PATTERN = /(?:^|\/)__tests__\//
const TEST_FILE_PATTERN = /\.(?:spec|test)\.[^/]+$/

export function normalizeUiRelativePath(filePath, uiRoot = UI_ROOT) {
  const normalizedPath = String(filePath ?? '').replaceAll('\\', '/')
  const normalizedRoot = String(uiRoot ?? UI_ROOT)
    .replaceAll('\\', '/')
    .replace(/\/+$/, '')

  let relative = normalizedPath
  if (normalizedRoot && normalizedPath.startsWith(`${normalizedRoot}/`)) {
    relative = normalizedPath.slice(normalizedRoot.length + 1)
  } else if (normalizedPath === normalizedRoot) {
    relative = ''
  } else if (/^(?:[A-Za-z]:\/|\/)/.test(normalizedPath)) {
    const uiMatch = normalizedPath.match(/(?:^|\/)ui\/(.+)$/)
    if (uiMatch) {
      relative = uiMatch[1]
    }
  }

  relative = relative.replace(/^\.\//, '')
  if (relative.startsWith('ui/')) {
    relative = relative.slice(3)
  }
  return relative
}

export function classifyLintScope(filePath, uiRoot = UI_ROOT) {
  const relative = normalizeUiRelativePath(filePath, uiRoot)
  if (TEST_DIR_PATTERN.test(relative) || TEST_FILE_PATTERN.test(relative)) {
    return 'test'
  }
  if (relative.startsWith('scripts/')) {
    return 'scripts'
  }
  if (relative.startsWith('src/')) {
    return 'production'
  }
  return 'scripts'
}

export function evaluateRatchetResults(
  results,
  ruleFloors = RULE_WARNING_FLOORS,
  uiRoot = UI_ROOT,
) {
  let errorCount = 0
  let warningCount = 0
  const counts = Object.create(null)
  const unlistedCounts = Object.create(null)
  const unlistedScopes = Object.create(null)

  for (const [ruleId, scopeFloors] of Object.entries(ruleFloors)) {
    counts[ruleId] = Object.create(null)
    for (const scope of Object.keys(scopeFloors)) {
      counts[ruleId][scope] = 0
    }
  }

  for (const result of results) {
    errorCount += result.errorCount ?? 0
    const scope = classifyLintScope(result.filePath, uiRoot)
    for (const message of result.messages ?? []) {
      if (message.severity === 1) {
        const ruleId = message.ruleId || UNKNOWN_RULE_ID
        warningCount += 1
        if (Object.prototype.hasOwnProperty.call(ruleFloors, ruleId)) {
          counts[ruleId][scope] = (counts[ruleId][scope] ?? 0) + 1
        } else {
          unlistedCounts[ruleId] = (unlistedCounts[ruleId] ?? 0) + 1
          if (!unlistedScopes[ruleId]) {
            unlistedScopes[ruleId] = new Set()
          }
          unlistedScopes[ruleId].add(scope)
        }
      }
    }
  }

  const exceeded = []
  const stale = []
  for (const [ruleId, scopeFloors] of Object.entries(ruleFloors)) {
    const ruleCounts = counts[ruleId] ?? Object.create(null)
    const scopes = new Set([...Object.keys(scopeFloors), ...Object.keys(ruleCounts)])
    for (const scope of scopes) {
      const floor = scopeFloors[scope] ?? 0
      const actual = ruleCounts[scope] ?? 0
      if (actual > floor) {
        exceeded.push({ ruleId, scope, actual, floor, delta: actual - floor })
      } else if (actual < floor) {
        stale.push({ ruleId, scope, actual, floor, slack: floor - actual })
      }
    }
  }

  const unlisted = Object.entries(unlistedCounts)
    .filter(([, actual]) => actual > 0)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([ruleId, actual]) => ({
      ruleId,
      actual,
      scopes: [...unlistedScopes[ruleId]].sort(),
    }))

  const passed =
    errorCount === 0 &&
    exceeded.length === 0 &&
    stale.length === 0 &&
    unlisted.length === 0

  let message
  if (passed) {
    const perRuleSummary = Object.entries(ruleFloors)
      .map(([ruleId, scopeFloors]) => {
        const ruleCounts = counts[ruleId] ?? Object.create(null)
        const ruleTotal = Object.values(ruleCounts).reduce((sum, n) => sum + n, 0)
        const scopeSummary = Object.entries(scopeFloors)
          .map(([scope, floor]) => `${scope}: ${ruleCounts[scope] ?? 0}/${floor}`)
          .join(', ')
        return `${ruleId}: ${ruleTotal} [${scopeSummary}]`
      })
      .join('; ')
    message = perRuleSummary
      ? `ESLint ratchet passed: 0 errors, ${warningCount} warnings (${perRuleSummary}).\n`
      : `ESLint ratchet passed: 0 errors, ${warningCount} warnings.\n`
  } else {
    const lines = [
      `ESLint ratchet failed: ${errorCount} error(s), ${warningCount} warning(s).`,
    ]
    if (errorCount > 0) {
      lines.push(
        `  - errors: ${errorCount} error(s) found. Fix all ESLint errors and re-run \`npm --prefix ui run lint\`.`,
      )
    }
    for (const { ruleId, scope, actual, floor, delta } of exceeded) {
      lines.push(
        `  - exceeded floor [${scope}]: ${ruleId}: ${actual} > ${floor} (+${delta}). ` +
          `Fix the new warning(s) in the ${scope} scope instead of raising the floor, ` +
          'then re-run `npm --prefix ui run lint`.',
      )
    }
    for (const { ruleId, scope, actual, floor, slack } of stale) {
      lines.push(
        `  - stale floor [${scope}]: ${ruleId}: ${actual} < ${floor} (-${slack}). ` +
          `Lower RULE_WARNING_FLOORS['${ruleId}'].${scope} in ui/scripts/eslint-ratchet.mjs to ${actual} ` +
          'and update AGENTS.md in this PR, then re-run `npm --prefix ui run lint`.',
      )
    }
    for (const { ruleId, actual, scopes } of unlisted) {
      lines.push(
        `  - unlisted warning rule: ${ruleId}: ${actual} > 0 (not in RULE_WARNING_FLOORS; scopes: ${scopes.join(', ')}). ` +
          "Fix the warning(s) or promote the rule to 'error' in ui/eslint.config.js, " +
          'then re-run `npm --prefix ui run lint`.',
      )
    }
    message = `${lines.join('\n')}\n`
  }

  const plainCounts = Object.fromEntries(
    Object.entries(counts).map(([ruleId, scopeCounts]) => [ruleId, { ...scopeCounts }]),
  )

  return {
    passed,
    errorCount,
    warningCount,
    counts: plainCounts,
    exceeded,
    stale,
    unlisted,
    message,
  }
}

export async function runCli() {
  const eslint = new ESLint({ cwd: UI_ROOT })
  const results = await eslint.lintFiles(['.'])
  const formatter = await eslint.loadFormatter('stylish')
  const formatted = await formatter.format(results)

  if (formatted) {
    process.stdout.write(formatted.endsWith('\n') ? formatted : `${formatted}\n`)
  }

  const evaluation = evaluateRatchetResults(results, RULE_WARNING_FLOORS)
  if (!evaluation.passed) {
    process.stderr.write(evaluation.message)
    process.exitCode = 1
  } else {
    process.stdout.write(evaluation.message)
  }
}

const isMain =
  process.argv[1] !== undefined &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)

if (isMain) {
  await runCli()
}

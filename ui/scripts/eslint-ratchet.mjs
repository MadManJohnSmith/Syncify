import path from 'node:path'
import process from 'node:process'
import { URL, fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'

// Bidirectional per-rule ESLint warning floors for `ui/`.
// Lower each rule's floor in the same PR whenever its warning debt is reduced
// so no unratcheted headroom is left behind, and promote the rule to `error`
// in `ui/eslint.config.js` once its floor reaches 0.
export const RULE_WARNING_FLOORS = Object.freeze({
  '@typescript-eslint/no-explicit-any': 379,
  '@typescript-eslint/no-unused-vars': 291,
})

export const UNKNOWN_RULE_ID = '<unknown>'

const UI_ROOT = fileURLToPath(new URL('..', import.meta.url))

export function evaluateRatchetResults(results, ruleFloors = RULE_WARNING_FLOORS) {
  let errorCount = 0
  let warningCount = 0
  const counts = Object.create(null)

  for (const ruleId of Object.keys(ruleFloors)) {
    counts[ruleId] = 0
  }

  for (const result of results) {
    errorCount += result.errorCount ?? 0
    for (const message of result.messages ?? []) {
      if (message.severity === 1) {
        const ruleId = message.ruleId || UNKNOWN_RULE_ID
        counts[ruleId] = (counts[ruleId] ?? 0) + 1
        warningCount += 1
      }
    }
  }

  const exceeded = []
  const stale = []
  for (const [ruleId, floor] of Object.entries(ruleFloors)) {
    const actual = counts[ruleId] ?? 0
    if (actual > floor) {
      exceeded.push({ ruleId, actual, floor, delta: actual - floor })
    } else if (actual < floor) {
      stale.push({ ruleId, actual, floor, slack: floor - actual })
    }
  }

  const unlisted = Object.entries(counts)
    .filter(
      ([ruleId, actual]) =>
        actual > 0 && !Object.prototype.hasOwnProperty.call(ruleFloors, ruleId),
    )
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([ruleId, actual]) => ({ ruleId, actual }))

  const passed =
    errorCount === 0 &&
    exceeded.length === 0 &&
    stale.length === 0 &&
    unlisted.length === 0

  let message
  if (passed) {
    const perRuleSummary = Object.entries(ruleFloors)
      .map(([ruleId, floor]) => `${ruleId}: ${counts[ruleId] ?? 0} (floor: ${floor})`)
      .join(', ')
    message = perRuleSummary
      ? `ESLint ratchet passed: 0 errors, ${warningCount} warnings (${perRuleSummary}).\n`
      : `ESLint ratchet passed: 0 errors, ${warningCount} warnings.\n`
  } else {
    const lines = [
      `ESLint ratchet failed: ${errorCount} error(s), ${warningCount} warning(s).`,
    ]
    if (errorCount > 0) {
      lines.push(`  - errors: ${errorCount} error(s) found. Fix all ESLint errors.`)
    }
    for (const { ruleId, actual, floor, delta } of exceeded) {
      lines.push(
        `  - exceeded floor: ${ruleId}: ${actual} > ${floor} (+${delta}). ` +
          'Fix the new warning(s) instead of raising the floor.',
      )
    }
    for (const { ruleId, actual, floor, slack } of stale) {
      lines.push(
        `  - stale floor: ${ruleId}: ${actual} < ${floor} (-${slack}). ` +
          `Lower RULE_WARNING_FLOORS['${ruleId}'] in ui/scripts/eslint-ratchet.mjs to ${actual} ` +
          'in this PR so no unratcheted headroom is left behind.',
      )
    }
    for (const { ruleId, actual } of unlisted) {
      lines.push(
        `  - unlisted warning rule: ${ruleId}: ${actual} > 0 (not in RULE_WARNING_FLOORS). ` +
          "Fix the warning(s) or promote the rule to 'error' in ui/eslint.config.js.",
      )
    }
    message = `${lines.join('\n')}\n`
  }

  return {
    passed,
    errorCount,
    warningCount,
    counts: { ...counts },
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

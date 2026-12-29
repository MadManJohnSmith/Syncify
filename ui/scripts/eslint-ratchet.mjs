import process from 'node:process'
import { URL, fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'

// Bidirectional ESLint warning floor for `ui/`.
// Lower this constant in the same PR whenever warning debt is reduced so no
// unratcheted headroom is left behind.
const WARNING_FLOOR = 672

const UI_ROOT = fileURLToPath(new URL('..', import.meta.url))

const eslint = new ESLint({ cwd: UI_ROOT })
const results = await eslint.lintFiles(['.'])
const formatter = await eslint.loadFormatter('stylish')
const formatted = await formatter.format(results)

if (formatted) {
  process.stdout.write(formatted.endsWith('\n') ? formatted : `${formatted}\n`)
}

let errorCount = 0
let warningCount = 0
for (const result of results) {
  errorCount += result.errorCount
  warningCount += result.warningCount
}

if (errorCount > 0) {
  process.stderr.write(
    `ESLint ratchet failed: ${errorCount} error(s) and ${warningCount} warning(s) (floor: ${WARNING_FLOOR}).\n`,
  )
  process.exitCode = 1
} else if (warningCount > WARNING_FLOOR) {
  const delta = warningCount - WARNING_FLOOR
  process.stderr.write(
    `ESLint ratchet failed: ${warningCount} warning(s) exceed WARNING_FLOOR (${WARNING_FLOOR}) by ${delta}. ` +
      'Fix the new warning(s) instead of raising the floor.\n',
  )
  process.exitCode = 1
} else if (warningCount < WARNING_FLOOR) {
  const slack = WARNING_FLOOR - warningCount
  process.stderr.write(
    `ESLint ratchet failed (stale floor): actual warning count (${warningCount}) is ${slack} below ` +
      `WARNING_FLOOR (${WARNING_FLOOR}). Lower WARNING_FLOOR in ui/scripts/eslint-ratchet.mjs to ${warningCount} ` +
      'in this PR so no unratcheted headroom is left behind.\n',
  )
  process.exitCode = 1
} else {
  process.stdout.write(
    `ESLint ratchet passed: 0 errors, ${warningCount} warnings (floor: ${WARNING_FLOOR}).\n`,
  )
}

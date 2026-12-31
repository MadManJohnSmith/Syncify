// Reglas propias de la UI (#259). Plugin local: sin dependencias nuevas y sin
// publicar nada. Las de specs se aplican a `src/__tests__/**`; `design-scale`
// (design-scale.js) a las pantallas rediseñadas, desde eslint.config.js.
import accessibleTableSemantics from './accessible-table-semantics.js'
import designScale from './design-scale.js'
import noSkippedHeadingLevels from './no-skipped-heading-levels.js'

const QUARANTINE = /quarantine:\s*#\d+/i
const SUITE_CALLEES = new Set(['it', 'test', 'describe', 'suite'])
const SLEEP_NAMES = new Set(['sleep', 'delay'])

/** `.only` / `.skip` solo con `// quarantine: #<issue>` en la misma linea o en la anterior. */
const quarantineOnly = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      missing:
        '`{{ name }}.{{ modifier }}` deja tests fuera de la suite sin rastro: anade `// quarantine: #<issue>` en la misma linea o en la anterior, o borra el modificador.',
    },
  },
  create(context) {
    const sourceCode = context.sourceCode
    const hasMarker = (line) =>
      sourceCode.getAllComments().some(
        (comment) => comment.loc.end.line === line && QUARANTINE.test(comment.value),
      )
    return {
      MemberExpression(node) {
        if (
          node.computed ||
          node.object.type !== 'Identifier' ||
          !SUITE_CALLEES.has(node.object.name) ||
          node.property.type !== 'Identifier' ||
          (node.property.name !== 'only' && node.property.name !== 'skip')
        ) {
          return
        }
        const line = node.loc.start.line
        if (hasMarker(line) || hasMarker(line - 1)) return
        context.report({
          node,
          messageId: 'missing',
          data: { name: node.object.name, modifier: node.property.name },
        })
      },
    }
  },
}

/** Esperas por reloj real en specs: `new Promise(r => setTimeout(r, n))` o `sleep(n)`. */
const noSleepInTests = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      sleep:
        'Un test que necesita esperar tiempo real esta mal: usa `vi.useFakeTimers()` + `advanceTimersByTimeAsync`, `vi.waitFor` o espera la condicion observable.',
    },
  },
  create(context) {
    const sourceCode = context.sourceCode
    return {
      CallExpression(node) {
        const callee = node.callee
        if (callee.type === 'Identifier' && SLEEP_NAMES.has(callee.name)) {
          context.report({ node, messageId: 'sleep' })
          return
        }
        if (callee.type !== 'Identifier' || callee.name !== 'setTimeout') return
        const insidePromiseExecutor = sourceCode
          .getAncestors(node)
          .some(
            (ancestor) =>
              ancestor.type === 'NewExpression' &&
              ancestor.callee.type === 'Identifier' &&
              ancestor.callee.name === 'Promise',
          )
        if (insidePromiseExecutor) context.report({ node, messageId: 'sleep' })
      },
    }
  },
}

/** Extraccion inline de mensajes de error (`e instanceof Error ? e.message : ...`). */
function findErrorInstanceofSubject(node) {
  if (!node) return null
  if (
    node.type === 'BinaryExpression' &&
    node.operator === 'instanceof' &&
    node.right.type === 'Identifier' &&
    node.right.name === 'Error'
  ) {
    return node.left
  }
  if (node.type === 'LogicalExpression' && node.operator === '&&') {
    return findErrorInstanceofSubject(node.left) || findErrorInstanceofSubject(node.right)
  }
  return null
}

function accessesMessageOf(node, subjectText, sourceCode) {
  if (!node) return false
  if (
    node.type === 'MemberExpression' &&
    !node.computed &&
    node.property.type === 'Identifier' &&
    node.property.name === 'message' &&
    sourceCode.getText(node.object) === subjectText
  ) {
    return true
  }
  if (node.type === 'MemberExpression') {
    return accessesMessageOf(node.object, subjectText, sourceCode)
  }
  if (node.type === 'CallExpression') {
    return accessesMessageOf(node.callee, subjectText, sourceCode)
  }
  if (node.type === 'LogicalExpression') {
    return (
      accessesMessageOf(node.left, subjectText, sourceCode) ||
      accessesMessageOf(node.right, subjectText, sourceCode)
    )
  }
  return false
}

function extractsMessageInStatement(stmt, subjectText, sourceCode) {
  if (!stmt) return false
  if (stmt.type === 'BlockStatement') {
    if (stmt.body.length !== 1) return false
    return extractsMessageInStatement(stmt.body[0], subjectText, sourceCode)
  }
  if (stmt.type === 'ReturnStatement') {
    return accessesMessageOf(stmt.argument, subjectText, sourceCode)
  }
  if (stmt.type === 'ExpressionStatement' && stmt.expression.type === 'AssignmentExpression') {
    return accessesMessageOf(stmt.expression.right, subjectText, sourceCode)
  }
  return false
}

const noInlineErrorExtraction = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      useFormatActionError:
        'Use `formatActionError(error, fallback?)` from `@/composables/useActionError` instead of inline `instanceof Error ? error.message : ...` extraction.',
    },
  },
  create(context) {
    const sourceCode = context.sourceCode
    return {
      ConditionalExpression(node) {
        const subject = findErrorInstanceofSubject(node.test)
        if (!subject) return
        const subjectText = sourceCode.getText(subject)
        if (accessesMessageOf(node.consequent, subjectText, sourceCode)) {
          context.report({ node, messageId: 'useFormatActionError' })
        }
      },
      IfStatement(node) {
        const subject = findErrorInstanceofSubject(node.test)
        if (!subject) return
        const subjectText = sourceCode.getText(subject)
        if (extractsMessageInStatement(node.consequent, subjectText, sourceCode)) {
          context.report({ node, messageId: 'useFormatActionError' })
        }
      },
    }
  },
}

export default {
  meta: { name: 'syncify-local' },
  rules: {
    'quarantine-only': quarantineOnly,
    'no-sleep-in-tests': noSleepInTests,
    'design-scale': designScale,
    'accessible-table-semantics': accessibleTableSemantics,
    'no-inline-error-extraction': noInlineErrorExtraction,
    'no-skipped-heading-levels': noSkippedHeadingLevels,
  },
}

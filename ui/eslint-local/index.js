// Reglas propias de la UI (#259). Plugin local: sin dependencias nuevas y sin
// publicar nada. Las de specs se aplican a `src/__tests__/**`; `design-scale`
// (design-scale.js) a las pantallas rediseñadas, desde eslint.config.js.
import designScale from './design-scale.js'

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

export default {
  meta: { name: 'syncify-local' },
  rules: {
    'quarantine-only': quarantineOnly,
    'no-sleep-in-tests': noSleepInTests,
    'design-scale': designScale,
  },
}

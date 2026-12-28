// Prevents skipped heading levels in Vue templates (WCAG 2.2 SC 1.3.1 / SC 2.4.6).
// Tracks heading depth across PageHeader (h1/h2), BaseModal (h2 dialog scope),
// SectionHeading, and raw <h1>–<h6> elements, including v-if / v-else-if / v-else branches.

const RAW_HEADING_RE = /^h([1-6])$/

function staticAttr(node, names) {
  for (const attr of node.startTag.attributes) {
    if (!attr.directive && names.includes(attr.key.name)) {
      return attr.value ? attr.value.value : ''
    }
  }
  return null
}

function numericProp(node, name) {
  for (const attr of node.startTag.attributes) {
    if (!attr.directive && attr.key.name === name && attr.value) {
      const n = Number(attr.value.value)
      if (Number.isInteger(n)) return n
    }
    if (
      attr.directive &&
      attr.key.name &&
      attr.key.name.name === 'bind' &&
      attr.key.argument &&
      attr.key.argument.type === 'VIdentifier' &&
      attr.key.argument.name === name &&
      attr.value &&
      attr.value.expression &&
      attr.value.expression.type === 'Literal' &&
      typeof attr.value.expression.value === 'number' &&
      Number.isInteger(attr.value.expression.value)
    ) {
      return attr.value.expression.value
    }
  }
  return null
}

function hasBooleanProp(node, names) {
  for (const attr of node.startTag.attributes) {
    if (!attr.directive && names.includes(attr.key.name)) {
      return attr.value ? attr.value.value !== 'false' : true
    }
    if (
      attr.directive &&
      attr.key.name &&
      attr.key.name.name === 'bind' &&
      attr.key.argument &&
      attr.key.argument.type === 'VIdentifier' &&
      names.includes(attr.key.argument.name) &&
      attr.value &&
      attr.value.expression &&
      attr.value.expression.type === 'Literal'
    ) {
      return Boolean(attr.value.expression.value)
    }
  }
  return false
}

function getDirectiveName(node, name) {
  return node.startTag.attributes.some(
    (attr) => attr.directive && attr.key.name && attr.key.name.name === name,
  )
}

function isTag(node, pascal, kebab) {
  return node.rawName === pascal || node.rawName === kebab
}

const noSkippedHeadingLevels = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      skippedLevel:
        'Heading <h{{ level }}> skips from level {{ previous }} to {{ level }}. Use <SectionHeading> or <h{{ expected }}> to keep heading levels monotonic.',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services || !services.defineTemplateBodyVisitor) return {}

    // Each scope tracks `{ currentLevel, baseLevel, branchSnapshots: Map<VElement, number | null> }`.
    const scopes = [{ currentLevel: null, baseLevel: 1, branchSnapshots: new Map() }]
    const currentScope = () => scopes[scopes.length - 1]

    return services.defineTemplateBodyVisitor({
      VElement(node) {
        const scope = currentScope()
        const parent = node.parent

        // Handle v-if / v-else-if / v-else so mutually exclusive branches
        // start from the heading depth active before the conditional chain.
        if (parent) {
          if (getDirectiveName(node, 'if')) {
            scope.branchSnapshots.set(parent, scope.currentLevel)
          } else if (getDirectiveName(node, 'else-if') || getDirectiveName(node, 'else')) {
            if (scope.branchSnapshots.has(parent)) {
              scope.currentLevel = scope.branchSnapshots.get(parent)
            }
          }
        }

        // BaseModal creates an isolated dialog heading scope (h2 unless hide-header).
        if (isTag(node, 'BaseModal', 'base-modal')) {
          const hideHeader = hasBooleanProp(node, ['hide-header', 'hideHeader'])
          scopes.push({
            currentLevel: hideHeader ? null : 2,
            baseLevel: hideHeader ? 1 : 2,
            branchSnapshots: new Map(),
          })
          return
        }

        // PageHeader emits h1 (default) or h2.
        if (isTag(node, 'PageHeader', 'page-header')) {
          const level = numericProp(node, 'level') === 2 ? 2 : 1
          scope.currentLevel = level
          scope.baseLevel = level
          return
        }

        // SectionHeading emits contextual parentLevel + 1 (or explicit level).
        if (isTag(node, 'SectionHeading', 'section-heading')) {
          const explicit = numericProp(node, 'level')
          const offset = numericProp(node, 'offset') ?? 0
          const effective =
            explicit !== null
              ? Math.min(6, Math.max(2, explicit))
              : Math.min(6, Math.max(2, scope.baseLevel + 1 + offset))
          if (explicit !== null && scope.currentLevel !== null && effective > scope.currentLevel + 1) {
            context.report({
              node: node.startTag,
              messageId: 'skippedLevel',
              data: {
                level: String(effective),
                previous: String(scope.currentLevel),
                expected: String(scope.currentLevel + 1),
              },
            })
          }
          scope.currentLevel = effective
          return
        }

        const rawMatch = RAW_HEADING_RE.exec(node.rawName)
        if (!rawMatch) return

        // Ignore headings explicitly marked aria-hidden="true".
        if (staticAttr(node, ['aria-hidden']) === 'true') return

        const level = Number(rawMatch[1])
        if (scope.currentLevel !== null && level > scope.currentLevel + 1) {
          context.report({
            node: node.startTag,
            messageId: 'skippedLevel',
            data: {
              level: String(level),
              previous: String(scope.currentLevel),
              expected: String(scope.currentLevel + 1),
            },
          })
        }
        scope.currentLevel = level
      },
      'VElement:exit'(node) {
        if (isTag(node, 'BaseModal', 'base-modal') && scopes.length > 1) {
          scopes.pop()
        }
      },
    })
  },
}

export default noSkippedHeadingLevels

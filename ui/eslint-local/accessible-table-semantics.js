// Guardrail de accesibilidad para tablas HTML (WCAG 2.2 SC 1.3.1):
//   - Todo `<table>` debe tener un nombre accesible via `<caption>`,
//     `aria-label` o `aria-labelledby`.
//   - Todo `<th>` debe declarar `scope` valido (`col`, `row`, `colgroup`,
//     `rowgroup`) o un `:scope` dinamico.

const VALID_SCOPES = new Set(['col', 'row', 'colgroup', 'rowgroup'])

function findStaticAttr(node, name) {
  return node.startTag.attributes.find((a) => !a.directive && a.key.name === name) ?? null
}

function hasNonEmptyStaticAttr(node, name) {
  const attr = findStaticAttr(node, name)
  return Boolean(attr && attr.value && attr.value.value.trim() !== '')
}

function hasBoundAttr(node, name) {
  return node.startTag.attributes.some(
    (a) =>
      a.directive &&
      a.key.name &&
      a.key.name.name === 'bind' &&
      a.key.argument &&
      a.key.argument.type === 'VIdentifier' &&
      a.key.argument.name === name,
  )
}

function hasCaptionChild(tableNode) {
  const checkChildren = (children) => {
    for (const child of children) {
      if (child.type !== 'VElement') continue
      const tag = child.rawName.toLowerCase()
      if (tag === 'caption') return true
      if (tag === 'template' && checkChildren(child.children)) return true
    }
    return false
  }
  return checkChildren(tableNode.children)
}

const accessibleTableSemantics = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      missingTableName:
        'HTML `<table>` must provide an accessible name via a `<caption>` child, `aria-label`, or `aria-labelledby` (WCAG 2.2 SC 1.3.1). Prefer the shared `<DataTable>` primitive.',
      missingThScope:
        'HTML `<th>` must declare a `scope` attribute (`col`, `row`, `colgroup`, or `rowgroup`) for WCAG 2.2 SC 1.3.1 compliance.',
      invalidThScope:
        'HTML `<th>` has invalid `scope="{{ value }}"`; expected one of `col`, `row`, `colgroup`, or `rowgroup`.',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services || !services.defineTemplateBodyVisitor) return {}
    return services.defineTemplateBodyVisitor({
      VElement(node) {
        const tag = node.rawName.toLowerCase()
        if (tag === 'table') {
          const hasName =
            hasCaptionChild(node) ||
            hasNonEmptyStaticAttr(node, 'aria-label') ||
            hasBoundAttr(node, 'aria-label') ||
            hasNonEmptyStaticAttr(node, 'aria-labelledby') ||
            hasBoundAttr(node, 'aria-labelledby')
          if (!hasName) {
            context.report({ node: node.startTag, messageId: 'missingTableName' })
          }
          return
        }

        if (tag === 'th') {
          if (hasBoundAttr(node, 'scope')) return
          const scopeAttr = findStaticAttr(node, 'scope')
          if (!scopeAttr || !scopeAttr.value || scopeAttr.value.value.trim() === '') {
            context.report({ node: node.startTag, messageId: 'missingThScope' })
            return
          }
          const value = scopeAttr.value.value.trim()
          if (!VALID_SCOPES.has(value)) {
            context.report({ node: scopeAttr, messageId: 'invalidThScope', data: { value } })
          }
        }
      },
    })
  },
}

export default accessibleTableSemantics

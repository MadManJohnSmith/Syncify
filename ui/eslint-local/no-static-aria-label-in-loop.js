// Guardrail de accesibilidad para acciones repetidas en bucles (WCAG 2.2
// SC 2.4.4, SC 2.4.6, SC 4.1.2):
//   - Prohíbe `aria-label` estático en `<button>`, `<a>`, `<RouterLink>` y
//     `<IconButton>` anidados dentro de `v-for` (o con `v-for` en el propio
//     elemento). Usa `:aria-label="formatActionLabel(...)"` o `:label`
//     dinámico con el nombre del ítem.

const TARGET_TAGS = new Set([
  'button',
  'a',
  'routerlink',
  'router-link',
  'iconbutton',
  'icon-button',
])

function hasVForDirective(node) {
  return node.startTag.attributes.some(
    (attr) => attr.directive && attr.key.name && attr.key.name.name === 'for',
  )
}

function findStaticAriaLabel(node) {
  return (
    node.startTag.attributes.find((attr) => !attr.directive && attr.key.name === 'aria-label') ??
    null
  )
}

const noStaticAriaLabelInLoop = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      staticAriaLabelInLoop:
        'Avoid static `aria-label="{{ value }}"` on `<{{ tag }}>` inside `v-for` (WCAG 2.2 SC 2.4.4 / SC 2.4.6 / SC 4.1.2). Bind a dynamic item-scoped label using `formatActionLabel(...)`.',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services || !services.defineTemplateBodyVisitor) return {}

    let vForDepth = 0

    return services.defineTemplateBodyVisitor({
      VElement(node) {
        const hasLoop = hasVForDirective(node)
        if (hasLoop) vForDepth += 1

        if (vForDepth > 0) {
          const tag = node.rawName.toLowerCase()
          if (TARGET_TAGS.has(tag)) {
            const staticAttr = findStaticAriaLabel(node)
            if (staticAttr) {
              context.report({
                node: staticAttr,
                messageId: 'staticAriaLabelInLoop',
                data: {
                  tag: node.rawName,
                  value: staticAttr.value ? staticAttr.value.value : '',
                },
              })
            }
          }
        }
      },
      'VElement:exit'(node) {
        if (hasVForDirective(node)) {
          vForDepth = Math.max(0, vForDepth - 1)
        }
      },
    })
  },
}

export default noStaticAriaLabelInLoop

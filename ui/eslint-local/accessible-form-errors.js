// Guardrail de accesibilidad para errores de formulario (WCAG 2.2 SC 3.3.1 / SC 1.3.1):
//   - Todo control (`<input>`, `<select>`, `<textarea>`) que declara `aria-invalid`
//     debe declarar tambien `aria-describedby` para enlazar el mensaje de error.
//   - Todo elemento inline de error con `role="alert"` dentro de un formulario o
//     junto a controles de entrada debe declarar un `id` estable para poder
//     enlazarse via `aria-describedby` (por ejemplo con `useFieldError`).

const FORM_CONTROL_TAGS = new Set(['input', 'select', 'textarea'])
const NON_FIELD_INPUT_TYPES = new Set(['checkbox', 'radio', 'hidden', 'button', 'submit', 'reset'])
const INTERACTIVE_BANNER_TAGS = new Set(['button', 'a'])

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

function hasAttr(node, name) {
  return hasNonEmptyStaticAttr(node, name) || hasBoundAttr(node, name)
}

function hasAnyAttrOrBound(node, name) {
  return Boolean(findStaticAttr(node, name)) || hasBoundAttr(node, name)
}

function isAlertRole(node) {
  const roleAttr = findStaticAttr(node, 'role')
  return Boolean(roleAttr && roleAttr.value && roleAttr.value.value.trim().toLowerCase() === 'alert')
}

function isSrOnly(node) {
  const classAttr = findStaticAttr(node, 'class')
  if (!classAttr || !classAttr.value) return false
  return classAttr.value.value.split(/\s+/).includes('sr-only')
}

function isFieldControl(node) {
  const tag = node.rawName.toLowerCase()
  if (tag === 'select' || tag === 'textarea') return true
  if (tag !== 'input') return false
  const typeAttr = findStaticAttr(node, 'type')
  if (!typeAttr || !typeAttr.value) return true
  return !NON_FIELD_INPUT_TYPES.has(typeAttr.value.value.trim().toLowerCase())
}

function containsDescendant(node, predicate) {
  for (const child of node.children ?? []) {
    if (child.type !== 'VElement') continue
    if (predicate(child) || containsDescendant(child, predicate)) return true
  }
  return false
}

function hasDirective(node, name) {
  return node.startTag.attributes.some(
    (a) => a.directive && a.key.name && a.key.name.name === name,
  )
}

function containsFieldControlWithinDepth(node, maxDepth) {
  if (maxDepth < 0) return false
  for (const child of node.children ?? []) {
    if (child.type !== 'VElement') continue
    if (isFieldControl(child)) return true
    if (hasDirective(child, 'for')) continue
    if (containsFieldControlWithinDepth(child, maxDepth - 1)) return true
  }
  return false
}

function hasDirectChildWithId(node) {
  return (node.children ?? []).some((child) => child.type === 'VElement' && hasAttr(child, 'id'))
}

function isInsideForm(node) {
  let current = node.parent
  while (current && current.type === 'VElement') {
    if (current.rawName.toLowerCase() === 'form') return true
    current = current.parent
  }
  return false
}

function hasNearbyFieldControl(node) {
  let anchor = node
  let container = node.parent
  if (container && container.type === 'VElement' && hasAnyAttrOrBound(container, 'aria-live')) {
    anchor = container
    container = container.parent
  }
  if (!container || container.type !== 'VElement') return false

  // Only inspect siblings preceding the alert (or inside the same non-v-for block)
  // so an unrelated collapsible search input rendered after an action error does
  // not falsely classify the action error as a form-field validation message.
  const siblings = (container.children ?? []).filter((child) => child.type === 'VElement')
  const anchorIndex = siblings.indexOf(anchor)
  const preceding = anchorIndex >= 0 ? siblings.slice(0, anchorIndex) : siblings
  return preceding.some(
    (sibling) => isFieldControl(sibling) || (!hasDirective(sibling, 'for') && containsFieldControlWithinDepth(sibling, 2)),
  )
}

const accessibleFormErrors = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      missingDescribedBy:
        'Form control `<{{ tag }}>` binds `aria-invalid` without `aria-describedby` (WCAG 2.2 SC 1.3.1 / SC 3.3.1). Wire the field with `useFieldError`.',
      missingAlertId:
        'Inline form error with `role="alert"` must declare a stable `id` (or `:id`) so form controls can reference it via `aria-describedby` (WCAG 2.2 SC 1.3.1 / SC 3.3.1). Wire the field with `useFieldError`.',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services || !services.defineTemplateBodyVisitor) return {}
    return services.defineTemplateBodyVisitor({
      VElement(node) {
        const tag = node.rawName.toLowerCase()

        if (FORM_CONTROL_TAGS.has(tag)) {
          if (hasAnyAttrOrBound(node, 'aria-invalid') && !hasAttr(node, 'aria-describedby')) {
            context.report({
              node: node.startTag,
              messageId: 'missingDescribedBy',
              data: { tag },
            })
          }
          return
        }

        if (!isAlertRole(node)) return
        if (isSrOnly(node)) return
        if (containsDescendant(node, (el) => INTERACTIVE_BANNER_TAGS.has(el.rawName.toLowerCase()))) {
          return
        }
        if (hasAttr(node, 'id')) return
        if (hasAnyAttrOrBound(node, 'aria-live') && hasDirectChildWithId(node)) return

        if (isInsideForm(node) || (!hasDirective(node, 'else-if') && hasNearbyFieldControl(node))) {
          context.report({
            node: node.startTag,
            messageId: 'missingAlertId',
          })
        }
      },
    })
  },
}

export default accessibleFormErrors

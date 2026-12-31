// Revision de escala del sistema de diseno Syncify Default (Tinta): las
// clases de Tailwind de una plantilla Vue solo pueden usar valores de la
// escala (ui/src/styles/tokens.css). Detecta lo que el diseno prohibe:
//   - colores sueltos (`bg-[#123456]`, `text-[rgb(...)]`): van por token;
//   - pasos de espaciado fuera de 4/8/10/12/14/16/20/24/32 (`p-1.5`, `gap-[6px]`);
//   - radios fuera de 4/8/12 (`rounded-[6px]`);
//   - texto clicable de menos de 12px (`text-[11px]` en un boton o enlace);
//   - objetivos de clic de menos de 32px (`h-7` en un boton);
//   - texto atenuado con opacidad (`text-ink/60`, `opacity-60` sobre texto).
// Solo lee clases estaticas y las cadenas literales de `:class`.

const SPACING_PREFIX =
  /^-?(p|px|py|pt|pb|pl|pr|ps|pe|m|mx|my|mt|mb|ml|mr|ms|me|gap|gap-x|gap-y|space-x|space-y)-/
const OFF_STEP = new Set(['1.5'])
/** 10 y 14px: pasos del Master Skeleton (conflicto #2), sueltos o como 2.5/3.5. */
const EXTRA_PX = new Set([10, 14])
const RADIUS_OK = new Set([0, 4, 8, 12])
const COLOR_ARBITRARY = /^-?[a-z][a-z-]*-\[(#|rgba?\(|hsla?\(|oklch\(|color-mix\()/i
const COLOR_UTILITY_PREFIX =
  '(?:bg|text|border(?:-(?:t|r|b|l|x|y|s|e))?|ring(?:-offset)?|inset-ring|outline|shadow|inset-shadow|fill|stroke|from|via|to|divide|placeholder|accent|caret|decoration)'
const RAW_PALETTE = new RegExp(
  `^${COLOR_UTILITY_PREFIX}-(?:(?:slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)-\\d{2,3}|white|black)(?:\\/|$)`,
)
const LEGACY_TOKEN = new RegExp(
  `^${COLOR_UTILITY_PREFIX}-(primary|primary-hover|background-light|background-dark|surface-dark|surface-light|surface-highlight|border-dark|sidebar|text-secondary|success|warning|purple)(?:\\/|$)`,
)
const TEXT_ALPHA = /^text-(?!\[)[a-z][a-z0-9-]*\/(\d+|\[[^\]]+\])$/
const DISABLED_VARIANTS = /(^|:)(disabled|aria-disabled|group-disabled|peer-disabled|group-aria-disabled)$/
const INTERACTIVE_TAGS = new Set(['button', 'a', 'router-link', 'routerlink', 'select', 'textarea', 'summary'])
const INTERACTIVE_ROLES = new Set(['button', 'link', 'tab', 'menuitem', 'option', 'switch', 'checkbox', 'radio'])
const SMALL_TARGET_EXEMPT_INPUTS = new Set(['checkbox', 'radio', 'range', 'hidden', 'file'])

/** `hover:md:text-[11px]` -> { variants: 'hover:md', base: 'text-[11px]' }; ignora `:` dentro de []. */
function splitVariants(token) {
  let depth = 0
  let cut = -1
  for (let i = 0; i < token.length; i++) {
    const ch = token[i]
    if (ch === '[') depth++
    else if (ch === ']') depth--
    else if (ch === ':' && depth === 0) cut = i
  }
  const base = token.slice(cut + 1).replace(/^!|!$/g, '')
  return { variants: cut >= 0 ? token.slice(0, cut) : '', base }
}

/** px de un valor arbitrario `[10px]` / `[0.625rem]`; null si no es una longitud. */
function arbitraryPx(value) {
  const m = /^\[(-?\d*\.?\d+)(px|rem)\]$/.exec(value)
  if (!m) return null
  const n = Number(m[1])
  return m[2] === 'rem' ? n * 16 : n
}

function staticAttr(node, name) {
  const attr = node.startTag.attributes.find((a) => !a.directive && a.key.name === name)
  return attr && attr.value ? attr.value.value : attr ? '' : null
}

function hasDirective(node, name, arg) {
  return node.startTag.attributes.some(
    (a) =>
      a.directive &&
      a.key.name &&
      a.key.name.name === name &&
      (!arg || (a.key.argument && a.key.argument.type === 'VIdentifier' && a.key.argument.name === arg)),
  )
}

function isInteractive(node) {
  const tag = node.rawName.toLowerCase()
  if (INTERACTIVE_TAGS.has(tag)) return true
  if (tag === 'input') return staticAttr(node, 'type') !== 'hidden'
  const role = staticAttr(node, 'role')
  if (role && INTERACTIVE_ROLES.has(role)) return true
  if (staticAttr(node, 'tabindex') === '0') return true
  return hasDirective(node, 'on', 'click')
}

/** Clases de un elemento: atributo estatico + literales de `:class` (cadenas, claves de objeto). */
function classTokens(node) {
  const out = []
  const push = (text, at) => {
    for (const t of String(text).split(/\s+/)) if (t) out.push({ token: t, node: at })
  }
  for (const a of node.startTag.attributes) {
    if (!a.directive && a.key.name === 'class' && a.value) push(a.value.value, a)
    if (a.directive && a.key.name && a.key.name.name === 'bind' && a.key.argument && a.key.argument.name === 'class' && a.value) {
      const walk = (n) => {
        if (!n || typeof n !== 'object') return
        if (n.type === 'Literal' && typeof n.value === 'string') push(n.value, a)
        else if (n.type === 'TemplateElement') push(n.value.cooked ?? n.value.raw, a)
        else if (n.type === 'Property' && !n.computed && n.key) {
          if (n.key.type === 'Literal') push(n.key.value, a)
          else if (n.key.type === 'Identifier') push(n.key.name, a)
          return
        }
        for (const k of Object.keys(n)) {
          if (k === 'parent' || k === 'loc' || k === 'range' || k === 'tokens' || k === 'comments') continue
          const v = n[k]
          if (Array.isArray(v)) v.forEach(walk)
          else if (v && typeof v.type === 'string') walk(v)
        }
      }
      walk(a.value.expression)
    }
  }
  return out
}

function hasOwnText(node) {
  return node.children.some(
    (c) => (c.type === 'VText' && c.value.trim() !== '') || c.type === 'VExpressionContainer',
  )
}

const designScale = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      color: '`{{ token }}`: color suelto. Usa un token de color (bg-surface, text-ink-2, border-line...) de main.css / tokens.css.',
      spacing: '`{{ token }}`: paso de espaciado fuera de la escala (4, 8, 10, 12, 14, 16, 20, 24, 32px). Sin 1.5 (6px).',
      radius: '`{{ token }}`: radio fuera de la escala (4, 8, 12px o full). Usa rounded-sm, rounded-md, rounded-lg o rounded-full.',
      smallText: '`{{ token }}`: texto clicable de menos de 12px. Lo clicable usa text-xs (12px) o mas; text-label-* es solo para metadatos.',
      smallTarget: '`{{ token }}`: objetivo de clic de menos de 32px. Usa h-8 / size-8 o mas, o agrega la clase target-min.',
      fadedText: '`{{ token }}`: texto atenuado con opacidad. El texto secundario usa text-ink-2 a opacidad completa.',
      darkVariant: '`{{ token }}`: no uses la variante `dark:`. Los temas se aplican con `[data-theme]` y tokens semánticos en main.css.',
      rawPalette: '`{{ token }}`: color de paleta cruda de Tailwind. Usa tokens semánticos (bg-surface, text-ink-2, border-line, bg-accent...).',
      legacyToken: '`{{ token }}`: alias legacy. Usa el token semántico equivalente (bg-surface, bg-base, border-line, text-ink-2, bg-accent, text-ok, text-warn).',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services || !services.defineTemplateBodyVisitor) return {}
    return services.defineTemplateBodyVisitor({
      VElement(node) {
        const interactive = isInteractive(node)
        const tokens = classTokens(node)
        const tokenSet = new Set(tokens.map((t) => splitVariants(t.token).base))
        const isIcon = [...tokenSet].some((t) => t.startsWith('material-symbols'))
        const inputType = node.rawName.toLowerCase() === 'input' ? staticAttr(node, 'type') : null
        const targetExempt =
          tokenSet.has('sr-only') ||
          tokenSet.has('target-min') ||
          [...tokenSet].some((t) => /^min-h-(8|9|1\d|[2-9]\d)$/.test(t) || /^min-h-\[(3[2-9]|[4-9]\d|\d{3,})px\]$/.test(t)) ||
          (inputType && SMALL_TARGET_EXEMPT_INPUTS.has(inputType))
        for (const { token, node: at } of tokens) {
          const { variants, base } = splitVariants(token)
          const report = (messageId) => context.report({ node: at, messageId, data: { token } })
          if (COLOR_ARBITRARY.test(base)) report('color')
          if (variants && variants.split(':').includes('dark')) report('darkVariant')
          if (RAW_PALETTE.test(base)) report('rawPalette')
          if (LEGACY_TOKEN.test(base)) report('legacyToken')
          const sp = SPACING_PREFIX.exec(base)
          if (sp) {
            const value = base.slice(sp[0].length)
            const px = arbitraryPx(value)
            if (OFF_STEP.has(value) || (px !== null && px !== 2 && !EXTRA_PX.has(Math.abs(px)) && Math.abs(px) % 4 !== 0)) report('spacing')
          }
          const rd = /^rounded(?:-(?:t|r|b|l|s|e|tl|tr|br|bl|ss|se|es|ee))?-(\[[^\]]+\])$/.exec(base)
          if (rd) {
            const px = arbitraryPx(rd[1])
            if (px === null ? !/^\[(9999px|50%|100%)\]$/.test(rd[1]) : !RADIUS_OK.has(px)) report('radius')
          }
          // La etiqueta del control (sus propias clases); los metadatos que lleve
          // dentro (badges, kbd, marcas de tiempo) pueden usar label-sm.
          if (interactive && !DISABLED_VARIANTS.test(variants)) {
            const ts = /^text-(\[[^\]]+\])$/.exec(base)
            const px = ts ? arbitraryPx(ts[1]) : null
            if ((px !== null && px < 12) || base === 'text-label-sm' || base === 'text-label-md') report('smallText')
          }
          if (interactive && !targetExempt && variants === '') {
            const hm = /^(h|size)-(\d+(?:\.\d+)?|\[[^\]]+\])$/.exec(base)
            if (hm) {
              const v = hm[2]
              const px = v.startsWith('[') ? arbitraryPx(v) : Number(v) * 4
              if (px !== null && px > 0 && px < 32) report('smallTarget')
            }
          }
          if (!isIcon && !DISABLED_VARIANTS.test(variants)) {
            if (TEXT_ALPHA.test(base)) report('fadedText')
            const op = /^opacity-(\d+)$/.exec(base)
            if (op && Number(op[1]) > 0 && Number(op[1]) < 100 && hasOwnText(node)) report('fadedText')
          }
        }
      },
    })
  },
}

const PIXEL_FONT_SIZE = /^text-\[\d*\.?\d+px\]$/

export const noPixelFontSize = {
  meta: {
    type: 'suggestion',
    schema: [],
    messages: {
      pixelFontSize:
        '`{{ token }}`: tamaño de fuente fijo en px. Usa un token de tipografía (`text-body-sm`, `text-title-md`...), una clase de escala (`text-xs`, `text-sm`...) o `rem` para que escale con el tamaño de texto del navegador (WCAG 1.4.4).',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services || !services.defineTemplateBodyVisitor) return {}
    return services.defineTemplateBodyVisitor({
      VElement(node) {
        for (const { token, node: at } of classTokens(node)) {
          const { base } = splitVariants(token)
          if (PIXEL_FONT_SIZE.test(base)) {
            context.report({ node: at, messageId: 'pixelFontSize', data: { token } })
          }
        }
      },
    })
  },
}

export default designScale

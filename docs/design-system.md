# Syncify — sistema de temas y diseño centralizado

La UI tiene **11 temas** conmutables **en runtime**: 5 estándar y 6 de servicio.
El mecanismo: un atributo `data-theme` en `<html>` que re-tematiza toda la app
al vuelo, porque las utilidades de Tailwind referencian variables CSS
(`@theme inline`), no valores.

- Temas estándar: `syncify` (default/fallback) · `tinta` · `camaleon` · `consola` · `riso`
- Temas de servicio: `spotify` · `apple_music` · `tidal` · `qobuz` · `deezer` ·
  `soundcloud` (paletas de marca, seleccionables en Ajustes → Apariencia)
- Definición de colores por tema: `ui/src/styles/main.css` (un bloque `[data-theme]`
  por cada uno de los 11)
- Escalas, layout, modales, toasts y densidad: `ui/src/styles/tokens.css`
- Configuración TypeScript centralizada: `ui/src/design/system.ts`
- Registro único de iconos: `ui/src/design/icons.ts`
- Registro y selección de tema: `ui/src/composables/useTheme.ts` — `VALID_STANDARD`,
  `VALID_SERVICE` y `THEMES` (clave `syncify.theme`)
- Anti-FOUC: script inline en `ui/index.html` que fija el tema guardado antes
  del primer paint; su lista `validos` contiene los 11 ids
- Variante `dark:`: `@custom-variant dark` en `main.css` cubre solo los 10 temas
  oscuros (`riso` queda fuera por ser claro). Es compatibilidad temporal mientras
  existan vistas en cuarentena legacy; las pantallas actuales no usan `dark:`.
- Tinte Camaleón: `ui/src/composables/useTint.ts` publica `--tint-h` (matiz
  dominante de la carátula) y `--tint-k` (intensidad, clave `syncify.tint`)

## Temas estándar

| Tema | Idea | color-scheme |
|---|---|---|
| `syncify` | Paleta principal de Stitch: superficies pizarra y acento violeta | dark |
| `tinta` | Monocromo: el único color llega de la carátula | dark |
| `camaleon` | Se tiñe con el color del disco en reproducción | dark |
| `consola` | Ámbar sobre carbón neutro, plano, sin glow | dark |
| `riso` | Papel frío con dos tintas: azul (interactivo) y rosa (suena) | light |

## Temas de servicio

Los 6 ids de `VALID_SERVICE` en `useTheme.ts` llevan la paleta de marca de su
servicio. Se definen igual que los estándar (bloque `[data-theme]` en
`main.css`) y aparecen en el mismo selector de Ajustes → Apariencia.

## Arquitectura centralizada (una sola fuente por decisión)

- `ui/src/styles/tokens.css`: escalas de espaciado, densidad, tipografía, radios,
  tamaño de iconos, objetivos mínimos (`--target-min`), motion y geometría de
  modales (`--modal-backdrop`, `--modal-w-sm/md/lg/xl`, `--modal-pad`,
  `--modal-radius`, `--drawer-w`), toasts (`--toast-w`, `--toast-radius`),
  popovers (`--popover-w`, `--popover-radius`), barras de progreso
  (`--progress-track-h`) y workspaces divididos (`--split-rail-w`,
  `--split-inspector-w`).
- `ui/src/design/system.ts`: defaults y políticas TypeScript (`MODAL_DEFAULTS`,
  `MODAL_SIZES`, `TOAST_POLICY`, `OVERLAY_LAYERS`, `WORKSPACE_LAYOUT`).
- `ui/src/design/icons.ts`: catálogo único de Material Symbols Outlined.
- `ui/src/components/ui/index.ts`: primitivas compartidas (`AppBadge`, `AppIcon`,
  `BaseModal`, `BrandMark`, `ConfirmDialog`, `EmptyState`, `ErrorMessage`,
  `FilterBar`, `PageHeader`, `PopoverPanel`, `ProgressBar`, `SeekBar`,
  `SegmentedTabs`, `SelectionBar`, `ShellBanner`, `SkeletonRows`,
  `WorkspaceSplit`).
- `ui/eslint-local/design-scale.js`: regla ESLint que en las pantallas migradas
  prohíbe `dark:*`, paletas crudas de Tailwind, alias legacy, colores arbitrarios,
  espaciados/radios fuera de escala, texto clicable < 12px y objetivos < 32px.
- `ui/eslint-local/screen-registry.js`: fuente única compartida entre ESLint y
  `ui/src/__tests__/styles/designTokens.spec.ts` para `CURRENT_SCREENS`,
  `LEGACY_VIEWS` y el techo decreciente `MAX_LEGACY_VIEWS` (cuarentena Option A).

## Tokens semánticos y sus utilidades

| Token CSS | Utilidad Tailwind | Papel |
|---|---|---|
| `--bg-base` | `bg-base` | Fondo de la app |
| `--bg-shell` | `bg-shell` | Chrome fijo: sidebar, header, barras |
| `--surface-1` | `bg-surface` | Tarjetas, paneles |
| `--surface-2` | `bg-elevated` | Elementos elevados, nav activa |
| `--surface-lowest` / `--surface-highest` | `bg-lowest` / `bg-highest` | Pozos de filtros y superficies elevadas |
| `--border` / `--border-hover` / `--border-strong` | `border-line` / `border-line-hover` / `border-line-strong` | Bordes semánticos |
| `--text-1` / `--text-2` / `--text-3` | `text-ink` / `text-ink-2` / `text-ink-3` | Texto primario / secundario / terciario |
| `--accent` / `--accent-hover` | `bg-accent`, `text-accent`, `bg-accent-hover` | Color interactivo |
| `--accent-soft` / `--accent-tint` / `--accent-ink` | `bg-accent-soft` / `bg-accent-tint` / `text-accent-ink` | Selección, tiles y acento legible |
| `--on-accent` | `text-on-accent` | Texto sobre acento |
| `--ok` / `--warn` / `--error` / `--info` | `text-ok` `text-warn` `text-error` `text-info` (y `bg-*`) | Semántica de estado |
| `--heart` | `text-heart`, `bg-heart` | Favoritos / «me gusta» |
| `--aura` | `background: var(--aura)` | Línea-aura superior del player |
| `--glow` | `box-shadow: var(--glow)` | Resplandor del player |
| `--prog` | `background: var(--prog)` | Relleno de barras de progreso |
| `--shadow-card` / `--shadow-pop` | `box-shadow: var(--shadow-card)` | Elevaciones |

Los alias legacy (`bg-primary`, `bg-surface-dark`, `bg-background-dark`,
`border-border-dark`, `text-text-secondary`, `text-success`…) solo se toleran en
`LEGACY_VIEWS` y subcomponentes fuera de `CURRENT_SCREENS`. Se eliminan de
`main.css` junto con `@custom-variant dark` únicamente cuando
`MAX_LEGACY_VIEWS` llegue a 0 **y** todos los subcomponentes compartidos bajo
`ui/src/components/` estén también cubiertos por `syncify/design-scale` (no solo
las vistas).

## Migración de pantallas (cuarentena Option A)

1. Cada lote migra una o varias pantallas de `LEGACY_VIEWS` a primitivas de
   `ui/src/components/ui/` y tokens semánticos de `tokens.css` / `main.css`.
2. Se mueve la ruta en `ui/eslint-local/screen-registry.js` desde `LEGACY_VIEWS`
   a `CURRENT_SCREENS` y se reduce `MAX_LEGACY_VIEWS` en el mismo PR.
3. `ui/src/__tests__/styles/designTokens.spec.ts` exige que toda vista de
   `ui/src/views/` (excepto `__prototype__/`) pertenezca exactamente a uno de
   los dos conjuntos y que `LEGACY_VIEWS.length === MAX_LEGACY_VIEWS`.

## Cómo añadir un tema nuevo

1. **Tokens**: añade un bloque `[data-theme="mi-tema"] { ... }` en
   `ui/src/styles/main.css` con TODAS las variables de un tema existente
   (`color-scheme` incluido) y añádelo a `@custom-variant dark` solo si es oscuro.
2. **Registro**: añade su `id` a `VALID_STANDARD` o `VALID_SERVICE` y su metadato
   a `THEMES` en `ui/src/composables/useTheme.ts`.
3. **Anti-FOUC**: añade el `id` a la lista `validos` del script inline de
   `ui/index.html`.

## Contrato del proyecto

- **Prohibido hardcodear hex o paletas crudas** en `CURRENT_SCREENS`. Los únicos
  hex viven en `main.css` (definición de temas), en valores de marca de
  servicios y en `quality-gold/silver/gray`.
- Usa utilidades semánticas (`bg-surface`, `text-ink-2`, `border-line`…) o
  `var(--token)` en estilos inline/`<style>`.
- Modales, drawers y overlays usan `BaseModal` (o `ConfirmDialog`); nunca se
  construye un backdrop `fixed inset-0` manual nuevo.
- Las reglas base globales (select, scrollbar, `.glass-panel`,
  `.material-symbols-filled`) van en `@layer base` de `main.css`, tokenizadas.

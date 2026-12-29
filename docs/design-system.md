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
- Variante `dark:`: eliminada de `ui/src/styles/main.css` (`@custom-variant dark`
  ya no existe); todas las vistas y componentes usan tokens semánticos bajo
  `[data-theme]`.
- Tinte Camaleón: `ui/src/composables/useTint.ts` publica `--tint-h` (matiz
  dominante de la carátula) y `--tint-k` (intensidad, clave `syncify.tint`)

## Temas estándar

| Tema | Idea | color-scheme |
|---|---|---|
| `syncify` | Paleta principal de Stitch: superficies pizarra y acento violeta | dark |
| `tinta` | Monocromo: el único color llega de la carátula | dark |
| `camaleon` | Se tiñe con el color del disco en reproducción | dark |
| `consola` | Ámbar sobre carbón neutro, plano, sin glow | dark |
| `riso` | Papel cálido risográfico con dos tintas: azul cobalto (interactivo) y rosa (suena) | light |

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
| `--border-field` | `border-line-field` | Contorno de campos (3:1); `forms.css` lo aplica a `--border` en inputs, selects y textareas |
| `--border-control` | `border-line-control` | Contorno de controles interactivos (≥ 3:1, WCAG 1.4.11): inputs, selects, textareas, botones secundarios/outline y pills |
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

`MAX_LEGACY_VIEWS` ya llegó a `0`, `CURRENT_SCREENS` cubre todo
`ui/src/components/**/*.vue` y todas las vistas de `ui/src/views/`,
y los alias legacy (`bg-primary`, `bg-surface-dark`, `bg-background-dark`,
`border-border-dark`, `text-text-secondary`, `text-success`…) junto con
`@custom-variant dark` fueron eliminados de `ui/src/styles/main.css`. Solo se
conservan los tokens de dominio `quality-gold/silver/gray` para las insignias
de calidad de audio (`ui/src/utils/serviceBadges.ts`).

## Migración de pantallas (cuarentena Option A)

1. Cada lote migra una o varias pantallas de `LEGACY_VIEWS` a primitivas de
   `ui/src/components/ui/` y tokens semánticos de `tokens.css` / `main.css`.
2. Se mueve la ruta en `ui/eslint-local/screen-registry.js` desde `LEGACY_VIEWS`
   a `CURRENT_SCREENS` y se reduce `MAX_LEGACY_VIEWS` en el mismo PR.
3. `ui/src/__tests__/styles/designTokens.spec.ts` exige que toda vista de
   `ui/src/views/` pertenezca exactamente a uno de
   los dos conjuntos y que `LEGACY_VIEWS.length === MAX_LEGACY_VIEWS`.

## Cómo añadir un tema nuevo

1. **Tokens**: añade un bloque `[data-theme="mi-tema"] { ... }` en
   `ui/src/styles/main.css` con TODAS las variables de un tema existente
   (`color-scheme` incluido).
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

## Reglas de diseño acordadas con el dueño

Decisiones del dueño durante el rediseño en Stitch (diciembre de 2026) y la
prueba de cierre de beta, con su fecha. Las de comportamiento y datos están en
`docs/adr/0027-decisiones-del-dueno-cierre-beta.md`.

**Fuente del diseño**

- Las pantallas finales son las del proyecto de Stitch «Syncify»
  (12729779746826381548), dadas por finales el 2026-12-18.
- El esqueleto maestro de Stitch manda solo en la distribución: posición,
  disposición y espaciado. Colores, tipografía, iconos y componentes salen del
  sistema de diseño (2026-12-15).
- La paleta violeta y dorado de Stitch es el tema por defecto, «Syncify»; Tinta
  sigue como tema seleccionable (2026-12-18). Se conservan Camaleón, Consola y
  Riso.
- Los textos de la interfaz van en inglés (2026-12-15).
- Espaciado 10/14 px y filas compactas de 38 px (2026-12-15).

**Estructura de las vistas**

- El título de cada vista coincide con su entrada en la barra lateral; Library
  se titula «Library» aunque la pestaña activa sea Tracks, Albums o Artists
  (2026-12-22).
- Las pestañas van siempre dentro de la tarjeta de cabecera de su vista, como
  en Library, en todas las vistas que tengan pestañas, con un solo componente
  de pestañas (2026-12-22).
- Las sub-vistas y pestañas (por ejemplo Tracks, Albums y Artists de Library)
  son transiciones dentro de la misma pantalla, no pantallas aparte
  (2026-12-15).
- Las migas de pan siguen los grupos de la barra lateral.
- La tarjeta de filtros de «06 · Downloads» (tarjeta, iconos y botones de
  filtro) es el estándar de filtros de toda la app (2026-12-18). Los filtros
  caben en una sola fila; lo demás va en un botón «Filters» que muestra cuántos
  hay activos (informe 7, 2026-12-22).
- Las cifras de cabecera van como texto en el subtítulo, no como píldoras
  (informe 19, 2026-12-22).
- La galería va debajo de la vista principal. Los ajustes de Lyrics y de
  Downloads son atajos a Settings. Reviews es un solo buzón con pestañas, y los
  avisos que piden una decisión llevan a Reviews.
- Favorites reúne pistas, álbumes y artistas, y conserva la pestaña Tracks
  (2026-12-22).
- En Library y Favorites, cada pestaña tiene selector de cuadrícula o lista
  (recordado por pestaña) y usa el estilo de lista de Tracks con carga
  automática al bajar (2026-12-22).
- En móvil, la barra inferior tiene Dashboard, Library, Playlists, Downloads y
  More.
- En Playlists, las copias en las cuentas ocupan una línea con su resumen y el
  detalle se despliega a demanda. Sin pulsarlo, solo se abre si un envío falló
  (2026-12-29).

**Calidad y conteos**

- El filtro de calidad de Library se separa en **Hi-Res** y **Lossless**
  (2026-12-22). La insignia de calidad de cada pista, en la columna de calidad
  de la lista de pistas, es pequeña y discreta y conserva sus colores: 10 px,
  alto de línea 16 px, sin relleno vertical (el dueño aclaró el 2026-12-23 que
  la pastilla demasiado grande era esa insignia, no el filtro).
- Las pistas de un álbum muestran «8 of 12» cuando la biblioteca y el
  lanzamiento no coinciden (2026-12-22).
- Los duplicados se cuentan por grupos en todas las vistas, y cada grupo se
  despliega para ver sus pistas (2026-12-22).

**Errores y avisos** (2026-12-15)

- Todo error tiene un botón para copiar el mensaje completo, y su texto es
  seleccionable y se puede expandir.
- Los avisos de error son persistentes: no desaparecen solos ni los desplaza
  otro aviso. Hoy hay un test de UI que exige lo contrario (que un error se
  descarte al pasar de tres avisos); la auditoría lo recoge en X-25 a X-27 y
  C-03.
- Los avisos se pausan al pasar el cursor por encima.
- En la vista de descargas no salen avisos salvo los de autenticación, y las
  descargas completadas se agrupan en uno (informe 12, 2026-12-22).

**Reproductor**

- Mini reproductor al pie de la barra lateral, con barra de progreso real de la
  canción (2026-12-18).
- Sus letras se abren con un botón: la tarjeta sube desde el mini reproductor y
  se queda fija hasta cerrarla. No se abre al pasar el cursor (2026-12-22, deja
  sin efecto el hover del 2026-12-18).
- En las letras, el primer cantante va al lado de inicio, los demás al contrario
  y el conjunto centrado. Los coros van debajo de su línea, al 62 % del tamaño,
  atenuados y a su propio tiempo. Una letra sin voces no cambia. El lado no es la
  única señal: un lector de pantalla oye quién canta cuando cambia la voz. Con
  «reducir movimiento» los coros tampoco hacen barrido (2026-12-29, ADR-0031).
- El crédito que pide una Fuente va al final de la letra, con enlace, en todas
  las vistas que la muestran (2026-12-29).
- Animaciones en las transiciones, en particular la portada y los datos de la
  pista que viajan del mini reproductor a la pantalla completa (2026-12-18).
- Reproductor completo: artista y álbum navegan a su vista, no hay píldora
  sobre la portada, y «Up next» va junto a «Back to Library» (2026-12-22).
- Por debajo de 1024 px, la portada y los datos van dentro del dock de
  controles (informe 2, 2026-12-22).
- La portada animada o estática se elige solo en la barra superior del
  reproductor completo, no bajo la portada. El mismo botón mueve o para el fondo
  y recuerda la elección; si la pista no tiene portada animada, el botón dice que
  solo afecta al fondo (2026-12-29).
- Las letras sincronizadas por línea y por palabra o sílaba usan la misma
  tipografía y los mismos estados (2026-12-29).
- El cambio Cozy/Compact es un fundido corto; con «reducir movimiento» es
  inmediato (informe 1, 2026-12-22).

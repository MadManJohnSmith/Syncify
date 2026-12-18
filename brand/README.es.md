# Marca de Syncify

[English](README.md)

Todos los logos, isotipos, logotipos y fuentes de marca que usa Syncify están en esta carpeta. La app, la web de producto y cualquier otro lugar que muestre la marca deben apuntar a estos archivos en lugar de guardar copias propias.

Las formas vienen de la identidad final diseñada en Stitch: pantalla 37 (logotipo Axis Pivot), pantalla 38 (isotipo Split Pulse y guía de marca) y pantalla 39 (homepage con la animación Axis Pivot).

## Carpetas

| Carpeta | Qué contiene | Cuándo usarla |
| --- | --- | --- |
| `svg/` | SVG cuyos colores leen las variables CSS `--logo-*`, con los colores del tema Syncify como respaldo | En línea en HTML o Vue, para que cada tema cambie el color de la marca |
| `svg-fijo/` | Los mismos SVG con colores hex fijos | Etiquetas `<img>`, Markdown, correo, todo lo que no lee variables CSS |
| `png/` | Exportaciones raster con colores fijos y `favicon.ico` | Iconos de la app, vistas previas en redes, lugares que piden un mapa de bits |
| `fonts/` | Inter, Unbounded 800 y JetBrains Mono 400/700 en `woff2`, con sus licencias OFL | Tipografía de marca alojada en el propio sitio |
| `tokens.css` | Paleta de marca, fuentes, valores por defecto de `--logo-*` y tiempos del pulso | Se importa una vez y cada tema sobrescribe `--logo-*` |

## Archivos

| Archivo | Contenido |
| --- | --- |
| `syncify-isotipo.svg` | Isotipo Split Pulse, 64 x 64, costura 1.8 (desde 56 px) |
| `syncify-isotipo-40.svg` | El mismo isotipo con costura 2.0, para unos 40 px |
| `syncify-isotipo-32.svg` | Costura 2.2, para 24 a 32 px |
| `syncify-isotipo-16.svg` | Costura 2.8, para 16 px (favicon) |
| `syncify-isotipo-mono-fondo-oscuro.svg` | Isotipo a una tinta para fondos oscuros |
| `syncify-isotipo-mono-fondo-claro.svg` | Isotipo a una tinta para fondos claros |
| `syncify-isotipo-construccion.svg` | Isotipo con guías de construcción y área de respeto |
| `syncify-wordmark.svg` | "Syncify" en Unbounded 800, con "ify" en el color de la segunda faceta |
| `syncify-wordmark-mono.svg` | Wordmark en `currentColor` |
| `syncify-wordmark-700.svg` | Wordmark en Unbounded 700, para tamaños pequeños |
| `syncify-lockup-horizontal.svg` | Isotipo y wordmark lado a lado (encabezado de escritorio: marca de 32 px, separación de 12 px, nombre de 15 px) |
| `syncify-lockup-compacto.svg` | Lockup compacto para móvil (marca de 24 px, separación de 8 px, nombre de 12 px) |
| `syncify-lockup-vertical.svg` | Lockup apilado, nombre a una tinta (marca de 28 px, separación de 4 px, nombre de 11 px) |
| `syncify-logotipo.svg` | Logotipo Axis Pivot: letras Inter 900 inclinadas de forma alterna sobre su eje |
| `syncify-logotipo-sobre-primario.svg` | Logotipo Axis Pivot para usar sobre el color primario |
| `syncify-logotipo-mono.svg` | Logotipo Axis Pivot en `currentColor` |
| `syncify-axis-pivot-alineado.svg` | Escenario de la animación Axis Pivot, letras alineadas |
| `syncify-axis-pivot-disperso.svg` | El mismo escenario, letras dispersas (inicio de la animación) |

Los nombres están en español (isotipo, logotipo) para coincidir con las pantallas de Stitch.

## Tokens de color

| Variable | Uso | Tema Syncify |
| --- | --- | --- |
| `--logo-facet-a` | Primera faceta del isotipo | `#ef4444` |
| `--logo-facet-b` | Segunda faceta del isotipo | `#38bdf8` |
| `--logo-seam` | Costura sobre las facetas | `#f8fafc` |
| `--logo-bone` | Color principal del nombre | `#f8fafc` |
| `--logo-ify` | "ify" en el wordmark | `#38bdf8` |
| `--logo-primary` | Letras Y, I, Y del logotipo | `#8069bf` |
| `--logo-secondary` | Letra C del logotipo | `#cdc0e8` |
| `--logo-on-primary` | Logotipo sobre el color primario | `#000000` |
| `--logo-pivot-a`, `--logo-pivot-b` | Puntos de pivote del escenario Axis Pivot | `#38bdf8`, `#ef4444` |
| `--logo-guide` | Guías de construcción | `#334155` |
| `--logo-mono-a`, `--logo-mono-b`, `--logo-mono-seam` | Isotipos a una tinta | según el archivo |

Un tema define estas variables en su elemento raíz. Por ejemplo, un tema puede usar su acento para la primera faceta, su segundo acento para la segunda y su color de fondo para la costura.

## Movimiento

Split Pulse: al pulsar, las dos facetas se separan 2.5 px en 280 ms y la costura escala a 1.08, con `cubic-bezier(0.22, 1, 0.36, 1)`; todo vuelve a reposo a los 420 ms.

Axis Pivot: cada letra empieza dispersa (desplazada y girada sobre su propio punto de pivote) y vuelve a la línea base a medida que el escenario entra en pantalla con el scroll. Con movimiento reducido activado, las letras empiezan alineadas.

## Licencias

Inter, Unbounded y JetBrains Mono usan la SIL Open Font License 1.1. Los textos de las licencias están en `fonts/`.

# Syncify brand

[Español](README.es.md)

Every logo, isotype, logotype and brand font that Syncify uses lives in this folder. The app, the product site and any other place that shows the brand should reference these files instead of keeping their own copies.

The shapes come from the final identity designed in Stitch: screen 37 (Axis Pivot logotype), screen 38 (Split Pulse isotype and brand spec) and screen 39 (homepage with the Axis Pivot animation).

## Folders

| Folder | What it holds | When to use it |
| --- | --- | --- |
| `svg/` | SVGs whose colours read the `--logo-*` CSS variables, with the Syncify theme colours as fallback | Inline in HTML or Vue, so each theme recolours the mark |
| `svg-fijo/` | The same SVGs with fixed hex colours | `<img>` tags, Markdown, email, anything that cannot read CSS variables |
| `png/` | Raster exports with fixed colours, and `favicon.ico` | App icons, social previews, places that need a bitmap |
| `fonts/` | Inter, Unbounded 800 and JetBrains Mono 400/700 as `woff2`, with their OFL licences | Self-hosted brand type |
| `tokens.css` | Brand palette, font faces, `--logo-*` defaults and the pulse timing | Import once, then override `--logo-*` per theme |

## Files

| File | Content |
| --- | --- |
| `syncify-isotipo.svg` | Split Pulse isotype, 64 x 64, seam 1.8 (use at 56 px and up) |
| `syncify-isotipo-40.svg` | Same isotype with seam 2.0, for about 40 px |
| `syncify-isotipo-32.svg` | Seam 2.2, for 24 to 32 px |
| `syncify-isotipo-16.svg` | Seam 2.8, for 16 px (favicon) |
| `syncify-isotipo-mono-fondo-oscuro.svg` | One-colour isotype for dark backgrounds |
| `syncify-isotipo-mono-fondo-claro.svg` | One-colour isotype for light backgrounds |
| `syncify-isotipo-construccion.svg` | Isotype with construction guides and clear space |
| `syncify-wordmark.svg` | "Syncify" in Unbounded 800, "ify" in the second facet colour |
| `syncify-wordmark-mono.svg` | Wordmark in `currentColor` |
| `syncify-wordmark-700.svg` | Wordmark in Unbounded 700, for small sizes |
| `syncify-lockup-horizontal.svg` | Isotype and wordmark side by side (desktop header: 32 px mark, 12 px gap, 15 px name) |
| `syncify-lockup-compacto.svg` | Compact lockup for mobile (24 px mark, 8 px gap, 12 px name) |
| `syncify-lockup-vertical.svg` | Stacked lockup, one-colour name (28 px mark, 4 px gap, 11 px name) |
| `syncify-logotipo.svg` | Axis Pivot logotype: Inter 900 letters tilted alternately on their axes |
| `syncify-logotipo-sobre-primario.svg` | Axis Pivot logotype for use on the primary colour |
| `syncify-logotipo-mono.svg` | Axis Pivot logotype in `currentColor` |
| `syncify-axis-pivot-alineado.svg` | Hero stage of the Axis Pivot animation, letters aligned |
| `syncify-axis-pivot-disperso.svg` | Same stage, letters scattered (start of the animation) |

The names are in Spanish (isotipo, logotipo) to match the Stitch screens.

## Colour tokens

| Variable | Used for | Syncify theme |
| --- | --- | --- |
| `--logo-facet-a` | First facet of the isotype | `#ef4444` |
| `--logo-facet-b` | Second facet of the isotype | `#38bdf8` |
| `--logo-seam` | Seam drawn over the facets | `#f8fafc` |
| `--logo-bone` | Main colour of the name | `#f8fafc` |
| `--logo-ify` | "ify" in the wordmark | `#38bdf8` |
| `--logo-primary` | Logotype letters Y, I, Y | `#8069bf` |
| `--logo-secondary` | Logotype letter C | `#cdc0e8` |
| `--logo-on-primary` | Logotype on the primary colour | `#000000` |
| `--logo-pivot-a`, `--logo-pivot-b` | Pivot dots of the Axis Pivot stage | `#38bdf8`, `#ef4444` |
| `--logo-guide` | Construction guides | `#334155` |
| `--logo-mono-a`, `--logo-mono-b`, `--logo-mono-seam` | One-colour isotypes | per file |

A theme sets these variables on its root element. For example, a theme can map the first facet to its accent, the second facet to its second accent and the seam to its background colour.

## Motion

Split Pulse: on press, the two facets move 2.5 px apart over 280 ms and the seam scales to 1.08, eased with `cubic-bezier(0.22, 1, 0.36, 1)`, then everything returns to rest by 420 ms.

Axis Pivot: each letter starts scattered (offset and rotated around its own pivot point) and returns to the baseline as the stage scrolls into view. With reduced motion turned on, the letters start aligned.

## Licences

Inter, Unbounded and JetBrains Mono are under the SIL Open Font License 1.1. The licence texts are in `fonts/`.

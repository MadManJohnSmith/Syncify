# Fuentes del rediseño en Stitch

Material de trabajo del rediseño de diciembre de 2026. Las reglas que salieron
de él están en `docs/design-system.md` («Reglas de diseño acordadas con el
dueño»); esta carpeta guarda de dónde vienen.

## Dónde está el diseño

- **Proyecto de Stitch «Syncify»** (12729779746826381548). Sus 15 pantallas
  seleccionadas son las finales desde el 2026-12-18; «02 · Library — Tracks» a
  1280 px quedó fuera. Es la fuente de verdad visual y se lee con
  `list_screens` del MCP de Stitch.
- La identidad de marca salió de las pantallas 37, 38 y 39 del mismo proyecto.
  Los ficheros están en `brand/`; las medidas y trazos exactos, en
  `identidad-stitch.md`.

## Contenido

| Ruta | Qué es |
|---|---|
| `tinta-DESIGN.md` | El sistema de diseño «Syncify Default» que se subió a Stitch (colores, tipografía, espaciado, componentes). El espaciado 10/14 px y las filas de 38 px se aprobaron aquí. La paleta por defecto de la app cambió después a la violeta y dorada de Stitch, y Tinta quedó como tema |
| `prompts/` | Un prompt por pantalla, con su orden de generación en `prompts/00-indice.md`. En inglés, como la interfaz |
| `inventario/` | Inventario de cada pantalla final contra el código: estructura, datos y estados que muestra, qué existe en la app y qué no. `states-modals.md` es el catálogo de modales, avisos, popovers y estados compartidos |
| `identidad-stitch.md` | Geometría, colores y animación del isotipo Split Pulse y del logotipo Axis Pivot |

Los inventarios citan como fuente las exportaciones HTML de cada pantalla
(`stitch/final/*.html`). Esas exportaciones no están en el repo: pesan unos
20 MB, casi todo imágenes incrustadas, y se pueden volver a sacar del proyecto
de Stitch. Las rutas de código de los inventarios son las del 2026-12-18.

En los textos de ejemplo de las maquetas, el usuario y el correo de muestra se
cambiaron por `@user` y `user@example.com`.

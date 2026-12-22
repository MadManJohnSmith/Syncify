# Prompts de Stitch para Syncify

Un prompt por pantalla, para el proyecto "Syncify – Pantallas importadas". Cada uno crea una pantalla nueva y pide a Stitch usar el sistema de diseño "Syncify Default" y la pantalla "Syncify — Unified Iconography Manual". Ninguno toma como referencia otra pantalla del proyecto: el marco de la app, los tokens esenciales y las reglas de casos límite van escritos en cada prompt, porque Stitch no sigue de forma fiable un DESIGN.md largo. Cada prompt lleva sus estados (vacío, cargando, error, parcial) de la parte N.

Los prompts están en inglés porque la interfaz de Syncify está en inglés.

## Orden de generación

Primero las pantallas que definen piezas compartidas; después las que solo las reutilizan.

1. 02 · Library → 02-library.md: tablas, filas, selección, menú de fila, mosaicos, insignias y la confirmación destructiva. Pantalla de prueba.
2. 01 · Dashboard → 01-dashboard.md: tarjetas KPI, paneles, gráficas y la lista de primeros pasos.
3. 13 · Global overlays → 13-global-overlays.md: búsqueda, popovers de la barra de estado, toasts, reproductor a pantalla completa, onboarding y splash.
4. 08 · Accounts → 08-accounts.md: filas de servicio y los estados de proveedor.
5. 05 · Reviews → 05-reviews.md: comparación lado a lado y decisiones con deshacer.
6. 12 · Settings → 12-settings.md: filas de ajustes y controles.
7. 03 · Playlists → 03-playlists.md
8. 04 · Favorites → 04-favorites.md
9. 06 · Downloads → 06-downloads.md
10. 07 · Migrate → 07-migrate.md
11. 09 · Metadata → 09-metadata.md
12. 10 · Lyrics → 10-lyrics.md
13. 11 · Logs → 11-logs.md

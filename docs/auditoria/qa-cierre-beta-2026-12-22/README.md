# Auditoría de calidad del cierre de beta (2026-12-22)

El dueño pidió el 2026-12-22 (llamada, 21:35 UTC) una revisión manual de cada
vista: que la información sea congruente, que esté bien diseñada, que cada
función exista y funcione como debe, y casos límite, con el trabajo repartido y
una pasada final para lo que necesita cruzar vistas.

Se hizo en seis partes de solo lectura sobre la rama `claude/beta-close-fixes`
(PR borrador #938), commits `9c37818` (informes 01 a 05) y `bf5e436` (06). Ninguna
cambió código. El Rust no compila en el entorno de la auditoría, así que los
hallazgos de backend salen de leer el código y cada uno lo dice.

## Ficheros

| Fichero | Alcance | Prefijo de ids |
|---|---|---|
| `00-fix-list.md` | Lista única de arreglos: 489 hallazgos fusionados en 400 (10 bloqueantes, 171 mayores, 181 menores, 38 de pulido), agrupados en paquetes por ficheros que tocan y ordenados por cuánto protegen los datos del usuario | todos |
| `01-library.md` | Dashboard, Library (Tracks, Albums, Artists), Favorites, páginas de álbum y artista | L- |
| `02-playlists-downloads-migrate.md` | Playlists, Smart Playlists, Downloads, Migrate | P-, D-, M- |
| `03-player.md` | Reproductores, cola, Lyrics y Metadata | PL- |
| `04-settings-accounts-reviews.md` | Settings, Accounts, Reviews, Duplicates, onboarding y temas | S- |
| `05-cross-cutting.md` | Búsqueda, menús contextuales, barra de selección, avisos, navegación, atajos, foco y diseño adaptable | X- |
| `06-cross-view.md` | Congruencia de la misma entidad entre vistas y de los componentes compartidos | C- |
| `repro-05/` | Tests de reproducción de la parte 05 | X- |

Los informes están en el idioma en que se escribieron (inglés o español) y se
guardan tal cual: son evidencia de una fecha, no estado vigente. Sus números de
línea son de los commits auditados.

## Qué se decidió y qué pasó después

- **Las seis decisiones** que la lista dejaba al dueño se respondieron el
  2026-12-22 entre las 22:16 y las 22:22 UTC. Están en
  `docs/adr/0027-decisiones-del-dueno-cierre-beta.md`, sección 7.
- **Regla del dueño para aplicar la lista:** arreglar lo roto sin quitar
  funciones (ADR-0027, sección 9).
- **Los 10 bloqueantes** se corrigieron en #938 el mismo día; lo de Rust lo
  comprueba el CI de ese PR. El resto de paquetes se aplica en orden en #938, o
  en el PR de Rust cuando necesitan backend. El avance real lo dice ese PR, no
  este fichero.
- El dueño pidió además buscar en toda la app cuatro tipos de fallo: descargas
  que ignoran el límite de calidad, avisos de éxito sin que se hiciera nada,
  botones sin acción y carpetas que el backend rechaza.

## `repro-05/`

Tres specs de Vitest que reproducen hallazgos de la parte 05: avisos (X-24 a
X-28), paleta de comandos y búsqueda. No corren en la suite: se escribieron para
copiarse a `ui/src/__tests__/` y ejecutarse con `npm --prefix ui run test:run`.

Resultado del 2026-12-22 sobre la cabeza `9c6f0c6` de #938 (suite de UI: 236
ficheros, 1722 tests en verde): X-03, X-04, X-07 y X-24 a X-28 siguen
reproduciéndose; X-01, X-02 y X-16 ya estaban corregidos.

Hay un test de UI existente de `useToast` que exige que los errores se
descarten al pasar de tres avisos. Contradice la regla del dueño de que los
errores son persistentes (`docs/design-system.md`, «Errores y avisos»): al
arreglar X-25 a X-27 hay que cambiar ese test por el comportamiento decidido,
no al revés.

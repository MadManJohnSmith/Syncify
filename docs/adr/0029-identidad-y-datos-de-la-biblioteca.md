# ADR-0029 — Identidad y datos de la biblioteca (#890, #81)

**Estado:** aceptado · **Fecha:** 2026-12-24

El dueño pidió el 2026-12-24 hacer los pendientes de descargas, letras y
metadata y fusionarlos a `main`. Este registro dice cómo se resolvieron #890
(identidad y deduplicación) y #81 (datos ya guardados).

## Qué pasa solo y qué pide confirmación

- **Al importar** (no toca filas anteriores salvo completarlas): el ISRC se
  guarda sin guiones ni espacios; una fecha `1970-01-01`, anterior a 1860 o más
  de dos años en el futuro se descarta; un lanzamiento con UPC absorbe la fila
  del mismo título y artista que llegó sin UPC si no contradice total de
  pistas, ID de proveedor ni posiciones.
- **Con confirmación** (Duplicates): fusiones de álbumes y artistas, ahora
  también importaciones parciales (mismo título letra por letra, mismo año o
  sin año, sin posiciones contradictorias) y nombres que difieren en tildes,
  «The» inicial o «&»/«and».
- **Con confirmación** (Duplicates, «Stored data»): reescribir ISRC, corregir
  fechas guardadas y devolver su fuente a las entradas de Apple Music.
- Antes de cualquiera de las dos cosas con confirmación se copia la base
  entera (`VACUUM INTO` verificado). Sin copia no se escribe. La reparación de
  datos no borra filas; una fusión confirmada retira las filas repetidas.

## Reglas

- Un instante Unix negativo es un disco anterior a 1970 y se conserva; solo el
  cero exacto es «sin dato».
- El id de biblioteca de Apple (`i.…`) sirve de fuente provisional: el id de
  catálogo lo reemplaza en la siguiente sincronización.
- Dos ISRC distintos siguen sin unirse solos (ADR-0027, sección 1).
- En Spotify, varios artistas propios son una colaboración: solo es
  recopilatorio un «Various Artists» explícito, o un lanzamiento de tipo
  `compilation` que no sea de un solo artista (dueño, 2026-12-25: «Sí,
  cámbialo»).

## Fuera de este cambio

- Enlazar pistas sin ISRC por huella solo es posible con el fichero
  descargado; el detector ya usa las huellas guardadas y título, artista y
  duración para proponer. No se calculan huellas nuevas.
- Las filas que ya quedaron marcadas como recopilatorio por error no se
  reescriben.
- ~~Los álbumes vacíos con UPC solo se proponen si tienen gemelo por UPC o por
  título; los demás no se envían a Reviews.~~ Ver la enmienda del 2026-12-26.
- `total_tracks` igual al recuento local: causa sin establecer en el issue.
- El disparador de 0079 sigue rechazando «Unknown Artist» (caso latente).

## Enmienda 2026-12-26 — Álbumes vacíos con UPC en Reviews (ADR-0027, sección 6)

- Reviews → Albums lista, calculados al leer, los álbumes sin pistas (ni
  propias ni enlazadas) con UPC: ligables (un solo álbum con pistas y ese UPC,
  sin ids en conflicto), ambiguos o sin gemelo.
- «Keep» y «Dismiss» solo sacan el álbum de la cola y se deshacen (migración
  0166). «Link to twin» es la fusión de siempre, con copia previa.
- Ningún camino borra un álbum con UPC por su cuenta: la pasada que rellena
  stubs solo los liga por UPC exacto y sin conflicto, con copia verificada, y
  la purga de huérfanos usa el criterio de ADR-0028 (sin stubs) y también copia
  antes.
- La fusión de álbumes conserva la decisión local de corazón (lo elegido a mano
  manda; entre dos, la más reciente; a igualdad, favorito).

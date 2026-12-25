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

## Fuera de este cambio

- Enlazar pistas sin ISRC por huella solo es posible con el fichero
  descargado; el detector ya usa las huellas guardadas y título, artista y
  duración para proponer. No se calculan huellas nuevas.
- Spotify sigue marcando como recopilatorio un álbum con varios artistas
  propios (lo fija `compilations_fragmentation_unification_test`), aunque la
  segunda pasada de la auditoría en #890 lo señala como causa de recopilatorios
  falsos. Cambiarlo es decisión del dueño. Las filas ya marcadas tampoco se
  reescriben.
- Los álbumes vacíos creados por UPC solo se proponen si tienen un gemelo por UPC
  o por título; los demás no llegan a Reviews.
- `total_tracks` igual al recuento local: causa sin establecer en el issue.
- El disparador de 0079 sigue rechazando «Unknown Artist» (caso latente).

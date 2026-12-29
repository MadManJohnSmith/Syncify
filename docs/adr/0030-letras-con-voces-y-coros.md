# ADR-0030 — Letras con varios cantantes y coros

**Estado:** aceptado · **Fecha:** 2026-12-29

El dueño pidió el 2026-12-29 que Syncify muestre las letras con dueto (varios
cantantes) y coros (voces de fondo) y que las prefiera al descargar.

## Decisión

- **Preferencia.** A igual calidad de sincronización gana la letra que distingue
  voces. Nunca se cambia sílaba o palabra por línea a cambio de voces. La misma
  regla elige la versión activa, detrás del Pin, de las letras del usuario, del
  nivel y del idioma, y delante de la prioridad de Fuente.
- **Formato.** El TTML canónico (`ttm:agent` y `x-bg`) vive en la base, en
  `lyrics_versions.vocal_ttml` (migración 0174), junto al LRC de esa misma
  versión. Se genera siempre desde lo entendido, no se guarda el XML ajeno.
  Traducciones y romanizaciones se descartan.
- **Ficheros.** El `.lrc` y los tags `LYRICS` siguen siendo LRC/ELRC estándar:
  sin XML ni prefijos de voz, y con los coros entre paréntesis.
- **XML de terceros.** Sin DTD ni entidades propias, 2 MiB como máximo.
- **Letra ya guardada.** «Refresh lyrics» y el recheck de karaoke la mejoran si
  la nueva añade voces al mismo nivel. El recheck no toca, ni en la base ni en
  el fichero, la que el usuario editó o fijó.

## Letra limpia y con tiempos fiables

Pedido por el dueño el mismo día, tras auditar los ficheros descargados: arreglar
la causa para cualquier usuario, no una lista de los casos vistos.

- **Un solo saneado** para las letras nuevas y las guardadas: entidades HTML,
  cabecera, créditos y tiempos. Un verso que nombra la canción no se borra: ante la
  duda, la línea se queda.
- **Tiempos incoherentes** (palabras desordenadas o más allá del final) nunca se
  guardan. La letra baja de nivel, así que gana otra Fuente si la hay.
- **Sin letra, con motivo.** Las descargas anotan qué contestó cada Fuente. Lo
  temporal se reintenta a las seis horas.
- **Lo ya guardado** se limpia con una acción del usuario, sin red, y sin tocar lo
  que el usuario editó o fijó. No se hace solo: reescribe ficheros.

El detalle está en `docs/features/lyrics.md`, §2.5, §2.8 y §2.10.

## Fuentes

| Fuente | Decisión | Motivo |
|---|---|---|
| LyricsPlus | Se conserva y ahora se busca por ISRC | 39 de 40 canciones de la prueba con ISRC; sin él se pierden voces y coros en la mitad |
| Unison | Se añade (`unison`) | TTML con voces y coros, sin credenciales |
| AMLL TTML DB | Fuera por ahora | 9 de 40 en la misma prueba |
| lrc.red | Fuera | Sin licencia ni garantías; LyricsPlus ya la consulta cuando recibe el ISRC |
| Better Lyrics | Fuera | Pide una clave que prohíbe compartir (401 en 33 de 40) |
| Paxsenix | Fuera | Solo admite clientes aprobados a mano (403) |

Las cifras son de la investigación previa del 2026-12-29; no hay un test que las
repita.

## Condiciones de Unison

La Unison Community License 1.0 permite usarla en aplicaciones con licencia OSI
si las letras son gratis para todos. A cambio:

- «Lyrics from Unison», con enlace a la canción y a quien la envió, aparece al
  final de la letra en todas las vistas que la muestran. El crédito viaja en la
  cabecera del TTML canónico, en el espacio `urn:syncify:lyrics`.
- La letra que se muestra viene siempre con su crédito: si no se puede
  conservar (una versión karaoke de otra duración), no se usa.
- Una letra retirada por Unison debe dejar de mostrarse cuando se sepa. Hoy no
  hay aviso automático: se borra desde Lyrics.
- La licencia no da derechos sobre la letra en sí. Su código es AGPL-3.0 y no se
  copia.

## Consecuencias

- Una canción sin voces cuesta una o dos peticiones más a Unison por búsqueda.
  Su fallo o su timeout de 6 s no detiene la cascada.
- Editar la letra la convierte en LRC del usuario: pierde las voces y el crédito.

# ADR-0030 — El audio se guarda como llega

**Estado:** aceptado · **Fecha:** 2026-12-29
**Origen:** decisión del propietario tras la auditoría de las descargas.
**Código:** `crates/syncify-flac-writer/src/silence_trim.rs`,
`src-tauri/src/services/silence_trimmer.rs`, `src-tauri/src/services/lyrics_timing.rs`,
`src-tauri/src/commands/trimmed_downloads.rs`; pruebas en
`src-tauri/tests/downloads_trimmed_edges_test.rs`.

## Contexto

Syncify recortaba el inicio y el final de cada FLAC descargado, sin ajuste para
apagarlo. Tomaba por silencio lo que sonara por debajo de −50 dB, y ahí caben
finales suaves y fundidos. En la auditoría, 2,063 de 4,278 ficheros habían
perdido parte de la canción. El fichero recortado, además, quedaba sin tabla de
búsqueda o con la numeración de tramas del original, y las letras sincronizadas
se adelantaban o atrasaban cuando se cortaba el inicio.

## Decisión

1. **De fábrica no se recorta nada**, tampoco para quien actualiza.
2. **Ajuste opcional** (`dl_trim_digital_silence`): quita solo silencio digital
   absoluto (muestras a cero) al inicio y al final de un FLAC, si dura 2 s o más,
   y deja 0.15 s. Un fundido o un ruido de fondo no son ceros y se quedan.
3. **Las letras siguen al audio**: si se quita el inicio, se mueven igual las
   marcas de la etiqueta, del `.lrc` y de la base.
4. **`downloads` anota lo quitado** (`trimmed_start_ms`, `trimmed_end_ms`). `NULL`
   es una descarga anterior a la migración 0177: no se sabe.
5. **Reparar lo ya recortado lo pide el usuario** en Ajustes → Downloads: Syncify
   busca las canciones, dice cuántas son y las vuelve a bajar solo si se confirma.
   Usa la acción de siempre (`redownload`), que conserva el fichero actual hasta
   que el nuevo pasa la verificación.

## Cómo se reconoce una descarga recortada

- **Inicio:** la primera trama del FLAC no es la número 0. Es seguro y dice
  cuánto falta.
- **Final:** el audio acaba justo en una trama completa y sin tabla de búsqueda.
  Puede pasar por azar, así que cuenta solo si el fichero dura al menos 1 s menos
  que en el catálogo.

**Límite:** un final recortado no se reconoce si el catálogo no trae duración o
la trae mal. La pantalla lo dice.

## Consecuencias

- Las descargas nuevas pueden traer silencio que antes se quitaba.
- La nueva descarga usa la calidad configurada en ese momento.
- Una letra que el usuario sincronizó de oído sobre un fichero recortado antes de
  la 0177 no se mueve: no hay forma de saber sobre qué audio la hizo.

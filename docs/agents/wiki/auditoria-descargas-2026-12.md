# Auditoría de descargas reales (2026-12-29)

Historia, no estado. Antes de publicar la 0.6.7, el dueño pidió revisar todos
los ficheros descargados por la 0.6.6 y corregir la causa de cada fallo «para
cualquier usuario, nada de fix de un solo caso». La auditoría se hizo en solo
lectura; los datos de la biblioteca no están en el repo.

## Qué falló y dónde estaba la causa (a `dcc3ddc7`)

- **Cuenta caducada que tapa un 404.** Un segundo intento con otra cuenta de
  Qobuz sin sesión convertía «id retirado» en «payload malformado» y cortaba
  el refresco por ISRC y el paso a otro servicio. Era el 82 % de los fallos.
  Lección: un 401/403 de una cuenta nunca pisa el veredicto de otra sana.
- **Estados HTTP buscados como texto.** Un id con «401» o «403» entre sus
  cifras se leía como rechazo de la cuenta. Desde esa fecha se usa
  `resolver::mentions_auth_status`.
- **Errores guardados como «no existe».** Un 429 de portadas animadas se
  cacheaba como «no hay portada». Un error temporal nunca es un «no».
- **Recorte de silencio a −50 dB.** Cortaba finales y fundidos en casi la mitad
  de los ficheros. Ver
  [`ADR-0030`](../../adr/0030-el-audio-se-guarda-como-llega.md).
- **Fechas de playlist perdidas.** Varios escritores omitían `added_at`, y
  `INSERT OR IGNORE` impedía rellenarlo después.
- **Métricas que no medían.** `metadata_completeness` era una constante por
  servicio, así que nadie vio que faltaban etiquetas.

## Decisiones del dueño (2026-12-29)

- El recorte queda apagado de serie; las canciones ya recortadas se vuelven a
  bajar solo a petición del usuario (ADR-0030).
- Letras con cantantes y coros, preferidas a igual sincronización; AMLL TTML DB
  queda fuera por cobertura
  ([`ADR-0031`](../../adr/0031-letras-con-voces-y-coros.md)).
- Portada animada dentro del audio y estática en la carpeta, con ajuste para
  llevar las dos dentro: Symfonium muestra la estática si la encuentra
  ([`ADR-0032`](../../adr/0032-portada-animada-y-estatica-en-flac.md)).
- Separar los álbumes homónimos ya fundidos se aplazó (#1258).

## Cómo se trabajó

- Diagnóstico y arreglo por carriles con áreas de fichero disjuntas y números
  de migración y de ADR reservados. Donde no se reservó el ADR, dos carriles
  eligieron el 0030 y hubo que renumerar.
- El límite de uso cortó cinco carriles a la vez con trabajo sin confirmar. Los
  encargos posteriores piden commits frecuentes.
- Los comandos de `AGENTS.md` omitían `--features syncify-tauri/test-helpers`:
  sin ella se saltaban las suites de integración sin aviso. Corregido en
  `91254cec`.

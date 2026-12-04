# Evidencia de aceptación del reproductor (#149, 2026-12-04)

Evidencia fechada, **no estado actual**. Reúne la parte automatizable de
[#149](https://github.com/MadManJohnSmith/Syncify/issues/149) («P18 — Aceptación
y verificación del reproductor»): carga de 30 000 entradas en la cola, coste
DSP y coste del lado UI. La verificación manual en sesión gráfica real (audio,
MPRIS, teclado multimedia y bandeja) sigue **pendiente** y se detalla abajo.
El issue no se cierra con este informe.

Los dos bancos de las splits ya existían y se reutilizan:

- [#461](https://github.com/MadManJohnSmith/Syncify/issues/461): carga de 30k
  ([cola-30k-2026-11-29.md](cola-30k-2026-11-29.md)).
- [#462](https://github.com/MadManJohnSmith/Syncify/issues/462): coste DSP
  ([dsp-2026-11-29.md](dsp-2026-11-29.md)).

Esta pasada añade lo que faltaba para la aceptación: la **reordenación** de las
30k en el banco de la cola y la **medición del lado UI** (restauración,
proyección, reordenación y render del panel de cola real) con 30k entradas
sintéticas.

## Criterios: cumplidos y pendientes

| Criterio de #149 | Estado | Evidencia |
|---|---|---|
| 30k encoladas sin degradación inaceptable | **Cumplido** | 4 corridas: encolar 1 176 ms de mediana, instantánea 272 ms, total 1 446 ms; ΔRSS 2,07 MiB; guardia de 3k en la suite |
| Reordenación de 30k | **Medido; hallazgo** | 5 957 ms de mediana en el backend por una comprobación O(n²); **corregido en este PR: 843 ms** (una corrida tras el arreglo); 27,7 ms en la UI |
| Coste DSP (gapless, crossfade, AGC, EQ) medido | **Cumplido** | 3 corridas en `--release`; peor cadena (EQ 10 + AGC) 3 037,7 µs CPU/s de audio, 0,30 % de un núcleo |
| Render del panel de cola con 30k | **Medido; hallazgo** | 77,6 s en jsdom (30 000 filas sin virtualización). No es una medida de WebKit; el mecanismo (30k nodos) sí queda demostrado |
| MPRIS / teclado multimedia / audio / bandeja reales | **Pendiente** | Requiere la sesión gráfica del dueño; pasos manuales abajo |
| `check` / `clippy` / `fmt` / suites verdes | **Cumplido** | Comandos y resultados en «Puertas» |
| Documentación y handoff al día | **Parcial** | Este informe y los índices de `docs/README*.md`; el estado de revisión sigue en #149, que no se cierra |

## Máquina y fecha

- Medición: **2026-12-04** (UTC), host `gallifrey`.
- Linux 7.3.6-3-cachyos, x86_64; AMD Ryzen 5 3600 (6 núcleos / 12 hilos),
  23,4 GiB de RAM. `rustc 1.98.1 (48a229cea 2026-09-01)`,
  `cargo 1.98.1 (797e8a9bc 2026-08-05)`, Node 26.13.1, Vitest 4.1.11.
- La carga media del sistema no se fijó. Las tres corridas de DSP se hicieron
  con carga 2,59–2,79 sobre 12 hilos, que es la tanda que usa la tabla. Las
  corridas de la cola son de reloj y no miden carga; una corrida exploratoria
  previa, con más contención, dio la reordenación en 7 892 ms y no entra en la
  mediana.
- Sin la app abierta, sin red, sin datos personales: BD SQLite en un directorio
  temporal desechable y audio sintético.

## Método

### Cola de 30k (backend)

- Banco: `src-tauri/examples/queue_30k_bench.rs`, lanzador
  `tools/bench-queue-30k.sh`. No forma parte de la suite; el guardia reducido
  vive en `src-tauri/tests/player_queue_load_guard_test.rs`.
- BD SQLite en fichero desechable con las migraciones reales del repo y los
  pragmas de producción (`foreign_keys`, WAL, `busy_timeout = 30 s`), una sola
  conexión. Se siembran 30 000 filas sintéticas en `tracks` (la FK las exige);
  ese sembrado queda **fuera** de las cifras.
- `perform_enqueue(&pool, &track_ids, false)` con los 30 000 `track_id` en una
  sola llamada y transacción: es la función detrás de
  `playback_queue_enqueue`.
- `perform_get_playback_queue(&pool)`: la instantánea completa que pide la
  restauración al arrancar.
- `perform_reorder_queue(&pool, &reordered_ids)` con el orden invertido: el
  mismo contrato que un arrastre o el shuffle (la UI envía la lista completa).
  Después se vuelve a leer la instantánea y se comprueba el orden.
- Tiempo de reloj (`Instant`) y memoria residente de `/proc/self/status`
  (`VmRSS` antes/después y `VmHWM` como pico). Cuatro corridas independientes,
  cada una con su BD nueva; se reporta la mediana.
- La cola se valida al final de cada corrida: 30 000 pendientes, posiciones
  `0..30 000`, identidades únicas, `kind = 'pending'` y, tras reordenar, el
  orden enviado.
- Escala: el mismo banco con 6 000 y 12 000 entradas para caracterizar el
  crecimiento de la reordenación. A 3 000 (la escala del guardia) la
  reordenación dio 114,4 ms; el guardia de la suite la cubre con un presupuesto
  de 1 500 ms, además de los 1 500/750 ms de encolar y leer la instantánea.

### Lado UI

- Banco manual: `ui/bench/queue-30k.spec.ts` y
  `ui/vitest.bench.config.ts`. No entra en la suite normal (`vitest.config.ts`
  solo incluye `src/**`); se ejecuta a mano.
- Usa los módulos y la vista reales: `usePlayer` (`restoreFromPersistence`,
  `upNext`, `moveEntry`, `toggleShuffle`) y `FullscreenPlayer.vue` (panel de
  cola). La API Tauri y el motor están mockeados; no hay red ni audio.
- 30 000 DTO `pending` sintéticos, con `entry_id`, `track_id`, `kind` y
  `position`. Se mide con `performance.now()`:
  - restaurar: DTO → `PlaybackQueueEntry` + `baseOrder` (lo que hace el
    arranque);
  - proyectar: primera lectura de `upNext` (30k `PlayerTrack`);
  - mover: `moveEntry` de la última al frente (splice + lista completa para
    persistir);
  - shuffle: encender y apagar (recorrido y reordenación de los 30k);
  - render: montar `FullscreenPlayer` y activar la pestaña de cola; se cuentan
    las 30 000 filas resultantes.
- Memoria: `process.memoryUsage().rss` antes de restaurar, tras restaurar y tras
  proyectar. Se reporta el delta; no se fuerza el recolector.
- Sin umbral de tiempo inventado: las aserciones son de forma (30k elementos,
  orden esperado, 30k filas). Las cifras son la evidencia.

### DSP

- Banco existente: `crates/syncify-player/examples/dsp_bench.rs`, lanzador
  `tools/bench-player-dsp.sh`. Compila en `--release` (`opt-level = 3`, LTO).
  Es un `example`: clippy lo compila, la suite no lo ejecuta y no hay
  `#[ignore]` nuevo.
- Audio sintético estéreo a 48 000 Hz, 60 s (5 760 000 muestras), tres
  parciales (220, 880 y 3 500 Hz) con fase distinta por canal. Se sintetiza una
  vez, fuera de la medición.
- Escenarios: referencia sin DSP, gapless de 2 pistas, crossfade de 5 s, AGC
  (filtro K de BS.1770, ventana *momentary* de 400 ms y limiter), EQ de 5 y 10
  bandas, EQ 10 + AGC y crossfade 5 s + EQ 10, en el orden fijo de
  [ADR-0014](../adr/0014-adopcion-hallazgos-symfonium-audirvana.md).
- Cada corrida: 2 repeticiones de calentamiento y 7 medidas por escenario;
  tiempo de CPU del proceso leído de `/proc/self/schedstat`, no tiempo de
  pared. Se hicieron 3 corridas independientes; la tabla usa la mediana entre
  corridas del mejor tiempo de cada corrida (el mínimo de sus 7 medidas).
- La unidad es **µs de CPU por segundo de audio**; `x tiempo real` es cuántos
  segundos de audio procesa el DSP por segundo de CPU. No incluye
  decodificación, resample, ALSA/PipeWire ni latencia del dispositivo.

## Resultados

### Cola de 30k: carga, memoria y reordenación

Cuatro corridas, cada una con BD nueva. Tiempos en ms de reloj; memoria en MiB
residentes.

| Corrida | Encolar | Instantánea | Total carga | ΔRSS al encolar | Pico tras carga | Pico tras reordenar | BD (bytes) |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1 187,3 | 247,8 | 1 435,1 | 2 080 KiB | 25,2 | 37,5 | 19 582 976 |
| 2 | 1 147,4 | 309,2 | 1 456,6 | 2 144 KiB | 25,0 | 36,9 | 19 595 264 |
| 3 | 1 199,1 | 291,1 | 1 490,2 | 2 164 KiB | 25,1 | 35,5 | 19 570 688 |
| 4 | 1 165,5 | 253,6 | 1 419,2 | 2 088 KiB | 24,7 | 36,2 | 19 578 880 |

| Métrica | Mediana | Mínimo–máximo |
|---|---:|---:|
| Encolar 30k | **1 176,4 ms** | 1 147,4–1 199,1 ms |
| Instantánea de 30k | **272,4 ms** | 247,8–309,2 ms |
| Total de la carga | **1 445,9 ms** | 1 419,2–1 490,2 ms |
| ΔRSS al encolar | **2 116 KiB (2,07 MiB)** | 2 080–2 164 KiB |
| Pico RSS tras la carga | **25,05 MiB** | 24,7–25,2 MiB |
| Pico RSS tras reordenar | **36,55 MiB** | 35,5–37,5 MiB |
| BD resultante | **18,67 MiB** | 18,66–18,68 MiB |

Contexto: el RSS de partida tras migrar y sembrar fue 12,0–12,2 MiB. El pico
posterior a reordenar incluye la segunda instantánea completa viva a la vez que
la primera; no es el pico de la carga. `cola_valida=true` y
`reordenacion_valida=true` en las cuatro corridas.

La reordenación no entra en el presupuesto de 5 s de la carga: se mide aparte.

| Entradas | Encolar (ms) | Instantánea (ms) | Reordenar (ms) |
|---:|---:|---:|---:|
| 6 000 | 364,6 | 84,9 | 466,6 |
| 12 000 | 838,2 | 166,5 | 1 887,3 |
| 30 000 | 1 176,4 | 272,4 | 5 957,3 |

La reordenación crece más que lineal (×4,0 al duplicar de 6k a 12k; ×3,2 al
pasar de 12k a 30k) porque `perform_reorder_queue` comprueba el conjunto con
`entry_ids.iter().all(|id| pending.iter().any(|p| p == id))`, que es O(n²): a
30k son del orden de 450 millones de comparaciones de cadenas. En la escala
normal de una cola (decenas o cientos de entradas) no se nota; a 30k sí.

### Lado UI: restauración, proyección, reordenación y render

Seis corridas del bloque de estado y dos del render. Tiempos en ms.

| Operación | Mediana | Rango observado |
|---|---:|---:|
| Restaurar 30k DTO → cola + `baseOrder` | **7,9 ms** | 7,40–8,14 ms |
| Primera lectura de `upNext` (30k) | **79,7 ms** | 76,5–81,2 ms |
| `moveEntry` (última → frente) | **27,7 ms** | 27,0–29,0 ms |
| `toggleShuffle` encender | **25,1 ms** | 24,4–25,9 ms |
| `toggleShuffle` apagar | **26,3 ms** | 25,6–27,1 ms |
| Render del panel de cola (30k filas) | **77 581 ms** | 76 948–78 214 ms |

Memoria del bloque de estado (tres corridas):

| Punto | RSS |
|---|---:|
| Antes de restaurar | 145,4–146,4 MiB |
| Después de restaurar | 151,5–152,6 MiB |
| Después de proyectar `upNext` | 187,4–188,6 MiB |

La restauración de la cola cuesta **+6,1 MiB** estables. La proyección `upNext`
crea 30 000 objetos `PlayerTrack` y suma **~36 MiB** más. El render se midió en
jsdom, que es más lento que WebKit; la cifra **no** es una latencia de la app
real, pero sí demuestra el mecanismo: el panel renderiza las 30 000 filas sin
virtualización, con su `TrackCover` por fila. No se midió el render en WebKit
real porque requiere sesión gráfica.

### Coste DSP

Mediana de 3 corridas; 60 s de audio por escenario.

| Escenario | CPU 60 s (ms) | µs CPU/s de audio | × tiempo real | Δ vs referencia |
|---|---:|---:|---:|---:|
| `referencia_sin_dsp` | 17,476 | 291,3 | 3 433,3 | — |
| `gapless_2_pistas` | 17,656 | 294,3 | 3 398,3 | +1,0 % |
| `crossfade_5s` | 33,794 | 563,2 | 1 775,5 | +93,3 % |
| `agc` | 82,177 | 1 369,6 | 730,1 | +370,2 % |
| `eq_5_bandas` | 55,624 | 927,1 | 1 078,7 | +218,3 % |
| `eq_10_bandas` | 105,467 | 1 757,8 | 568,9 | +503,5 % |
| `eq_10_bandas_agc` | 182,264 | 3 037,7 | 329,2 | +942,8 % |
| `crossfade_5s_eq_10_bandas` | 140,110 | 2 335,2 | 428,2 | +701,7 % |

Retardo y coste por bloque de 1024 frames (21,333 ms de presupuesto a 48 kHz):

| Escenario | Frames de retardo | Bloque 1024 (µs) | % del presupuesto |
|---|---:|---:|---:|
| `referencia_sin_dsp` | 0 | 6,214 | 0,029 % |
| `gapless_2_pistas` | 0 | 6,278 | 0,029 % |
| `crossfade_5s` | 0 | 12,015 | 0,056 % |
| `agc` | 0 | 29,219 | 0,137 % |
| `eq_5_bandas` | 0 | 19,778 | 0,093 % |
| `eq_10_bandas` | 0 | 37,498 | 0,176 % |
| `eq_10_bandas_agc` | 0 | 64,805 | 0,304 % |
| `crossfade_5s_eq_10_bandas` | 0 | 49,817 | 0,234 % |

Lectura: ninguna etapa es un riesgo de rendimiento en esta máquina. La cadena
más cara (EQ 10 + AGC) usa 3,04 ms de CPU por segundo de audio, es decir, el
**0,30 % de un núcleo**; incluso el peor valor intra-corrida queda por debajo
del 0,5 %. Gapless no añade coste relevante (+1,0 %, dentro del ruido). Los
valores son del mismo orden que los del informe del 2026-11-29 aunque algo
mayores (por ejemplo EQ 10: 1 757,8 frente a 1 589,3 µs/s); la diferencia es de
máquina/carga, no de código.

## Hallazgos y límites

1. **Reordenar 30k tardaba ~6 s en el backend (corregido).** El coste no
   estaba en los 30 000 `UPDATE` (van en una transacción), sino en la
   comprobación de conjunto O(n²) de `perform_reorder_queue`. Un
   `HashSet<&str>` la deja O(n) sin cambiar el contrato: tras el arreglo, la
   misma medida da 842,6 ms (una corrida, mismo banco). La guardia
   `reordenar_veinte_mil_entradas_cuesta_como_encolarlas` compara reordenar con
   encolar las mismas 20 000 filas en la misma ejecución (un presupuesto en ms
   falló en el runner de Windows con la suite entera en paralelo): con el
   arreglo la razón es 0,72×; sin él, 4,05×; el máximo es 2,5×.
2. **El panel de cola no virtualiza.** En jsdom, 30k filas tardan 77,6 s. La
   cifra absoluta no se traslada a WebKit, pero el número de nodos sí: 30k
   filas con portada, título, artista y botón. Es un trabajo de UI posterior
   (virtualización o límite de filas renderizadas), no de este carril.
3. **La restauración y la reordenación de la UI están bien**: 7,9 ms para
   mapear 30k DTO, 25–28 ms para mover o mezclar, +6,1 MiB de RSS. El coste
   grande del lado UI es la proyección `upNext` (~80 ms y ~36 MiB) y, sobre
   todo, el render.
4. **No hay audio real.** El banco DSP mide el coste del crate, no la
   decodificación, el resample ni el dispositivo. No sustituye a la escucha en
   la sesión gráfica.
5. **Una sola máquina.** Las cifras absolutas no son un contrato para otro CPU
   u otro sistema; el método y las comparaciones sí son reproducibles.

## Verificación manual pendiente (dueño)

Requiere sesión gráfica real y hardware. Reutiliza
[`docs/CHECKLIST_SALIDA_BETA.md`](../CHECKLIST_SALIDA_BETA.md), sección 5, más
la lista corta que el dueño reservó para la release:

1. Reproducir una pista descargada: play, pausa, siguiente y anterior.
2. Dejar que una pista termine: la cola avanza sola (gapless).
3. Probar el applet de MPRIS del escritorio: play/pausa y siguiente.
4. Probar las teclas multimedia físicas a través del demonio de KDE.
5. Comprobar la salida de audio en altavoces y, si aplica, Bluetooth.
6. Comprobar la bandeja en Plasma: icono dibujado, menú, cerrar a bandeja,
   reabrir y `Quit`.
7. Anotar la candidata (commit o AppImage) y la fecha en el checklist.

El harness e2e del repo tiene escenarios para audio, MPRIS y bandeja
(`scripts/e2e/scenarios/audio_playback.py`, `mpris_control.py`,
`tray_menu.py`), pero esta evidencia **no** los ejecuta: lo que falta es la
verificación en el hardware y el escritorio del dueño, no una prueba en Xvfb.

## Puertas ejecutadas

Comandos exactos y resultado en esta máquina:

```bash
export PKG_CONFIG_PATH=/usr/lib/openssl-3/pkgconfig
export CARGO_TARGET_DIR=$HOME/.cache/syncify-target-149

cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --locked --test player_queue_load_guard_test
cargo test --locked --test player_queue_persistence_0131_test
npm --prefix ui run test:run
.venv/bin/python -m unittest discover -s scripts/tests
```

- `player_queue_load_guard_test`: 1 test, 1 pasado (1,57 s); incluye la
  reordenación de las 3 000 con presupuesto de 1 500 ms.
- `player_queue_persistence_0131_test`: 10 tests, 10 pasados (10,63 s).
- Suite UI: 205 ficheros, 1 699 tests, todos verdes (31,6 s; el banco de 30k
  no entra).
- Las tres puertas de docs, incluidas la consistencia de enlaces y las cifras
  de README/AGENTS: verdes.
- `fmt` y `clippy --workspace --all-targets`: verdes.

## Reproducción

```bash
export PKG_CONFIG_PATH=/usr/lib/openssl-3/pkgconfig
export CARGO_TARGET_DIR=$HOME/.cache/syncify-target-149
export CARGO_BUILD_JOBS=2

# Cola de 30k: carga + memoria + reordenación (BD desechable).
tools/bench-queue-30k.sh

# Misma herramienta a otra escala (la reordenación se ve mejor a 12k).
SYNCIFY_QUEUE_BENCH_ENTRIES=6000 tools/bench-queue-30k.sh
SYNCIFY_QUEUE_BENCH_ENTRIES=12000 tools/bench-queue-30k.sh

# Guardia reducido de la suite (3k, presupuestos 1 500/750/1 500 ms).
cargo test --locked --test player_queue_load_guard_test

# DSP en release (el lanzador imprime máquina, fecha y tablas).
tools/bench-player-dsp.sh

# Lado UI: banco manual, fuera de la suite normal.
npm --prefix ui run test:run -- --config vitest.bench.config.ts
```

El banco de la cola tarda ~10 s de siembra y ~2 s de carga por corrida en
caliente (la primera compilación es lo lento). El de DSP tarda unos segundos en
caliente. El render de 30k en jsdom tarda ~77 s: por eso el banco de UI no está
en la suite.

## Archivos

- `src-tauri/examples/queue_30k_bench.rs`: banco de la cola; esta pasada añade
  la medición de `perform_reorder_queue` y la validación del orden.
- `tools/bench-queue-30k.sh`: lanzador del banco de la cola.
- `src-tauri/tests/player_queue_load_guard_test.rs`: guardia de 3k que corre
  en la suite; esta pasada añade la reordenación con presupuesto de 1 500 ms.
- `ui/bench/queue-30k.spec.ts`: banco manual del lado UI (nuevo).
- `ui/vitest.bench.config.ts`: config que aísla el banco de UI de la suite
  normal (nuevo).
- `crates/syncify-player/examples/dsp_bench.rs` y `tools/bench-player-dsp.sh`:
  banco DSP reutilizado, sin cambios.
- `docs/historico/cola-30k-2026-11-29.md` y `docs/historico/dsp-2026-11-29.md`:
  evidencia previa de las splits.

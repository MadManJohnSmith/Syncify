# DT-M — Protocolo de identidad de audio (mismo máster)

**Estado:** pre-registrado antes de medir pares reales · **Fecha:** 2026-12-08
**Ámbito:** herramienta de QA **fuera de la app**, post-beta (#658). No toca
`src-tauri`, no toca `ui`, no usa la biblioteca del usuario y no sale a la red.

Este documento fija qué se mide para decidir si dos ficheros de audio son el
mismo **máster** y con qué umbrales. Los umbrales y la herramienta se congelan
con SHA-256 antes de ver datos reales. La pregunta de «mismo release» incluye
además edición, carátula y metadatos: el audio solo puede responder a la parte
sonora, y este protocolo no la extrapola.

## Qué mide

Para cada par (A, B), `tools/identity_audio_bench/measure.py` produce un JSON
por par con un `pair_id` opaco y **sin títulos, artistas, álbumes, años, rutas
ni nombres de cuenta**.

| Medida | Definición | Para qué sirve |
|---|---|---|
| Duración | Muestras decodificadas / tasa, y diferencia B−A y ratio | Un corte, un fade distinto o un empalme cambian la duración |
| Huella | Chromaprint con `fpcalc -raw`, similitud `1 − Hamming/(32·n)` en el mejor desplazamiento ±24 ítems | Corrobora contenido global; se omite con razón si no hay `fpcalc` |
| Loudness | EBU R128 (`ffmpeg -af ebur128=peak=true`): integrada LUFS, LRA y true peak; diferencias B−A | Distingue un remaster de ganancia de una simple recodificación |
| Balance espectral | Reparto de energía por bandas (20–150, 150–2k, 2k–6k, 6k–16k Hz) como dB relativo al total; diferencia por banda | Detecta un EQ o una mezcla distinta sin confundirlo con +3 dB de ganancia |
| Anulación | Alinear por correlación cruzada, igualar ganancia por mínimos cuadrados y restar: `10·log10(E(B−gA)/E(gA))` | La prueba principal: el mismo contenido se cancela; dos mezclas no |

La anulación usa hasta 180 s (los primeros con más energía), el balance
espectral hasta 30 s y la huella hasta 120 s. El JSON declara esos topes y el
método de cada medida. Si `ffmpeg` falta, la sonoridad cae a una aproximación
BS.1770 en stdlib y el campo `method` lo dice; **el protocolo prohíbe comparar
cifras de métodos distintos**.

## Cómo se decide

La regla vive en `tools/identity_audio_bench/protocol.py`. Se aplica en este
orden:

1. **N (distinto máster)** si hay al menos una diferencia dura:
   duración, residuo de anulación, loudness, huella o balance espectral.
2. **? (incierto)** si no hay diferencia dura pero falta una medida que S
   exige, o si alguna cae en la zona gris.
3. **S (mismo máster)** solo si la prueba de anulación está disponible con
   solape suficiente, no hay diferencia dura y no hay bloqueo. La huella, la
   sonoridad y el balance espectral son corrobadores: si faltan, no bloquean;
   la duración y la anulación sí son estructurales.

Un `?` **no se convierte** en S ni en N. Es una cola de audición humana: se
escucha el par completo, lo revisan dos adjudicadores de forma independiente y,
si sigue sin resolverse, se queda como `?` y se excluye del denominador de
aciertos. Los `?` no se usan para reajustar umbrales dentro de la misma
congelación: un umbral nuevo exige una versión nueva del protocolo y un freeze
nuevo. El motivo queda en `blockers`/`signals` para que la revisión sea
auditable.

### Umbrales

```json
{
  "protocol": "DT-M-audio-identity/v2",
  "thresholds": {
    "duration_same_max_s": 0.35,
    "duration_diff_min_s": 0.50,
    "duration_diff_min_ratio": 0.01,
    "residual_same_max_db": -18.0,
    "residual_diff_min_db": -8.0,
    "loudness_same_max_lu": 1.0,
    "loudness_diff_min_lu": 2.5,
    "fingerprint_same_min": 0.90,
    "fingerprint_diff_max": 0.65,
    "spectral_same_max_db": 2.0,
    "spectral_diff_min_db": 8.0,
    "min_null_overlap_s": 0.50
  }
}
```

Justificación, escrita antes de mirar pares reales:

- **Duración 0.35 s / 0.50 s / 1 %.** El padding de contenedores y el priming
  de códecs mueven décimas: AAC ronda 20–50 ms, MP3 ~26 ms y algunos
  contenedores Ogg más. 0.35 s absorbe eso y el redondeo de duraciones
  declaradas; por encima de 0.50 s ya no es padding y se considera edición. El
  1 % solo puede endurecer la decisión fuera de esa banda de padding
  (`delta > 0.35 s`): así 2.00 s + 30 ms de padding, con ratio 1.5 %, sigue
  siendo S, mientras que 0.40 s con ratio 2 % ya es N.
- **Residuo de anulación −18 dB / −8 dB.** En señales sintéticas de este repo
  medimos FLAC −120 dB, AAC 128k −44 dB, MP3 192k −39 dB, Opus 128k −31 dB.
  −18 dB deja margen para música real con pérdida (que no se cancela tan bien
  como un tono) sin llegar a confundir contenido distinto. −8 dB es el otro
  extremo: dos mezclas independientes, aun después de igualar ganancia, rondan
  0 dB; el ruido audible añadido queda por encima de −8 dB en la prueba de
  aceptación.
- **Loudness 1.0 LU / 2.5 LU.** 1 LU cubre la tolerancia de medición y una
  recodificación sin remasterizar; +3 LU es un remaster de ganancia inequívoco
  y debe ser N. La zona 1.0–2.5 LU es `?` a propósito: no se adivina si el
  cambio es de máster o de medición.
- **Huella 0.90 / 0.65.** Mismo audio recodificado conserva la huella; dos
  másters distintos suelen caer muy por debajo. Si no hay `fpcalc`, la medida
  se omite (`available: false` + `reason`) y **no** se trata como 0.0, que la
  regla leería como «distinto».
- **Bandas 2 dB / 8 dB.** El reparto es independiente de la ganancia, así que
  +3 dB no lo mueve (en los tests, <0.2 dB). Un códec con pérdida sí puede
  mover bandas (Opus 128k midió 2.76 dB en el caso sintético), por eso 8 dB es
  el umbral de N y la zona 2–8 dB solo se anota: no veta S por sí sola.
- **Solape mínimo 0.5 s.** Menos de medio segundo no permite una anulación
  estable; se declara `?`.

## Anonimización para el adjudicador

`tools/identity_audio_bench/blind.py` escribe un fichero por par con
`blind_id` (12 hex, SHA-256 del `pair_id` con separación de dominio) y **solo**
las claves de la allowlist `duration`, `fingerprint`, `loudness`, `spectral`,
`null_test`, `source_errors`, `analysis`. No hay veredicto en el fichero ciego:
el adjudicador no ve la salida de la regla. El `pair_id` tampoco deriva de la
ruta ni del nombre: se calcula con los SHA-256 del contenido.

## Congelación

`tools/identity_audio_bench/freeze.py` genera y verifica
`docs/DT-M-protocolo-audio-identidad.sha256`, un manifiesto de texto con el
SHA-256 de este documento y de todos los módulos de producción de la
herramienta (no de los tests). Demuestra que protocolo y código existían antes
de medir pares reales; no es una firma criptográfica.

```bash
PYTHONPATH=tools python3 -m identity_audio_bench freeze --write
PYTHONPATH=tools python3 -m identity_audio_bench freeze --check
```

Cambiar un umbral o el código que lo aplica invalida el manifiesto: hay que
subir la versión del protocolo y volver a congelar, dejando el anterior como
evidencia histórica.

### Correcciones previas a la primera corrida real (2026-12-09)

No se ha medido ningún par real todavía: no hay `.jsonl` ni `out/` en el árbol
y la fase 1 no mide pares. Antes de la primera corrida se corrigen fallos de
implementación **sin cambiar los umbrales ni la versión del protocolo**:

- La congelación hashea contenido canónico LF: un checkout Windows con CRLF ya
  no invalida los hashes.
- Alineación: se refinan también los lags negativos; si ninguna refinación
  tiene una ventana con energía, `align` devuelve no disponible en vez de
  elegir un lag.
- La media de las ventanas de correlación se calcula una vez (antes era O(n²)).
- Remuestreo con FIR windowed-sinc: un tono de 12 kHz que baja de 48 a 32 kHz
  ya no deja una imagen de 4 kHz que el balance espectral contara como
  contenido.
- El tope de decodificación se aplica antes de reservar toda la grabación, en
  WAV y en ffmpeg; un payload PCM truncado es `DecodeError`.
- El ratio de duración solo actúa fuera de la banda de padding de 0.35 s.
- `measure` escribe JSONL de una línea también cuando la salida es stdout.

El manifiesto se regenera con `freeze --write` en la misma fecha.

### v2 — alineación sobre el primer núcleo con energía (2026-12-11, #703)

Sigue sin haberse medido ningún par real. `align` refinaba el lag sobre los
primeros 0,5 s de la ventana de análisis: si el par abría con silencio, ese
núcleo no tenía energía, ninguna refinación puntuaba y la anulación quedaba en
`no_overlap` aunque hubiera audio útil justo después. Eso **cambia lo medido**,
así que el protocolo sube de versión (`DT-M-audio-identity/v2`) y el manifiesto
se congela de nuevo; los umbrales no cambian.

- `align` busca, dentro de la ventana de energía, el primer núcleo de 0,5 s
  (paso de 0,1 s) cuyo RMS llega al 50 % del RMS de la ventana y a un suelo
  de 1e-3 (≈ −60 dBFS), y correlaciona y refina desde ahí. Un par sin ningún
  núcleo así sigue siendo `no_overlap`: no se elige un lag.
- Con el núcleo lejos del inicio, `right` se lee desde `núcleo − lag máximo`,
  de modo que un lag negativo ve el audio previo del otro fichero.
- Un fichero que empieza con energía mide igual que en v1 (el núcleo es el
  inicio de la ventana).

## Aceptación sintética

La regla debe separar estos casos, generados con señales deterministas en
`tools/identity_audio_bench/tests/synth.py` (WAV PCM, sin red ni audio real):

| Caso sintético | Veredicto esperado | Señal que lo decide |
|---|---|---|
| Copia idéntica / WAV recodificado a FLAC | S | anulación < −18 dB, duración y loudness iguales |
| WAV recodificado a AAC 128k | S | anulación ≈ −44 dB en el caso sintético |
| Mismo tono +3 LU de ganancia | N | `delta_lu` ≥ 2.5 aunque la anulación sea < −80 dB |
| Mezcla distinta (otras frecuencias) | N | anulación > −8 dB |
| Recorte de duración | N | diferencia de duración > 0.5 s |
| Ruido audible añadido | N | anulación > −8 dB |
| Huella corta (<40 ítems) | se omite, no 0.0 | `available: false` + `reason` |
| Mismo contenido con 0,75 s de silencio inicial y desplazado | lag recuperado, anulación medible | `align` arranca en el primer núcleo con energía (v2) |

Los tests propios comprueban además que la salida JSON no contiene rutas ni
etiquetas, que la medición es determinista y que el manifiesto de freeze
verifica el árbol. Los casos que necesitan `ffmpeg` se saltan de forma
controlada si no está, con la razón escrita; los casos de veredicto base no
dependen de binarios externos.

## Límites: qué NO demuestra

- **No demuestra identidad de release.** Dos ficheros pueden ser el mismo
  máster y pertenecer a ediciones distintas (bonus tracks, carátulas, países).
  Eso es metadata y no se mide aquí.
- **No es forense.** La anulación se calcula sobre una ventana de hasta 180 s,
  con ganancia global y sin corrección de EQ, fase por bandas ni deriva de
  reloj. Dos másters distintos que solo difieran después de esa ventana pueden
  parecer S si el resto coincide; el protocolo no lo oculta.
- **No mide calidad.** Un AAC 96k y un FLAC del mismo máster pueden dar S; S no
  significa «buena copia», significa «mismo contenido de audio bajo estas
  medidas».
- **No sustituye la escucha.** `?` es una cola de audición, y S/N son
  evidencia para un adjudicador, no una decisión automática de la app.
- **No usa red, cuentas ni la biblioteca del usuario.** Los pares los aporta
  quien ejecuta la herramienta; el banco no busca, descarga ni identifica
  ficheros.
- **Fase 1 no mide pares reales.** Esta entrega construye la herramienta, el
  protocolo y la aceptación sintética; no publica aciertos sobre datos reales
  ni toca el banco `tools/jev_identity_bench/` de #658.

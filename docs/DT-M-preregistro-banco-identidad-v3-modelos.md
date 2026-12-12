# DT-M · Addendum v3 del pre-registro: comparación de modelos

**Estado:** congelado el 2026-12-11, antes de la primera llamada a cualquiera de
los modelos añadidos. **Issue:** #539 (DT-M). **Depende de:** el PR #839
(pre-registro v2, banco y corrida con `jev-1.13-free`), que no está fusionado.
**Hashes:** `docs/DT-M-preregistro-banco-identidad-v3-modelos.sha256`
(`sha256sum -c` desde la raíz).

El v2 mide una sola ruta de servicio, `jev-1.13-free` por OpenCode. Este
addendum fija, antes de medir, cómo se corre **el mismo banco** con otros cuatro
modelos de OmniRoute y cómo se decide cuál da mejores resultados. No cambia el
corpus, la partición, las formulaciones, la regla v2 ni el criterio de adopción
del v2; añade modelos y una regla para compararlos. Cambiar cualquiera de las
cosas fijadas aquí invalida la comparación y abre un v4.

Excepción acotada al v1: el v1 prohibía «sustituir a Jev por otro modelo si
falla» y otras rutas. Esa regla protege la ruta de producción. Este addendum
corre otros modelos **solo para comparar**, en el banco, fuera de la app. Un
fallo de un modelo no se resuelve con otro: se informa como incompleto.

## Modelos

| modelo | ruta | adaptador |
|---|---|---|
| `jev-1.13-free` | OpenCode System One (`scripts/jev_systemone.py`), corrida v2 reutilizada | ninguno |
| `openrouter/antdigital/lingdt-decision-fast-1.0:free` | OmniRoute `/v1/systemone` | `none` |
| `openrouter/perplexity/pplx-decider-flash-v1.3:free` | OmniRoute `/v1/systemone` | `perplexity` |
| `openrouter/perplexity/pplx-decider-v1.3:free` | OmniRoute `/v1/systemone` | `perplexity` |
| `openrouter/respan/span-01-lite:free` | OmniRoute `/v1/systemone` | `respan` |

OmniRoute vive en otra máquina y se llega por un túnel SSH a
`http://localhost:20128/v1/systemone`. Mismo contrato que System One: `POST`
con `{model, state, questions}` y `Authorization: Bearer <clave>`. La clave está
en `~/.config/syncify-bench/omniroute.key` (600, fuera del repo): no se imprime,
no se copia y no se guarda en ningún resultado. El cliente es
`tools/jev_identity_bench/providers.py`.

### Reutilización de la corrida v2 para Jev

La corrida v2 con `jev-1.13-free` se reutiliza **si y solo si** coinciden
(a) el SHA-256 del corpus, (b) los cinco `question_hash` y (c) la semilla, y la
corrida no es simulada. `compare.load_result` lo comprueba y se niega si algo
difiere; en ese caso se repite la corrida de Jev con el mismo cliente. La
corrida v2 usó 4 hilos y ningún reintento; la concurrencia no cambia lo medido.

### Adaptadores

Un adaptador cambia la **forma** del mensaje, nunca el texto de las
formulaciones. Las `instructions`, los `criteria` y las etiquetas de las cinco
formulaciones llegan idénticas a todos los modelos, con los `question_hash` del
v2.

- `none`: el cuerpo del v2 sin cambios.
- `perplexity`: a toda pregunta `noul` sin `criteria` se le añade `criteria`
  con el **mismo** texto de sus `instructions` (y al revés si solo hubiera
  `criteria`). Las cinco formulaciones del banco ya traen `instructions`, así
  que el adaptador es, en la práctica, una garantía y no cambia nada de lo que
  se envía; el motivo es el error 400 «Noul question must have criteria or
  instructions» que el propietario observó con preguntas `noul` mínimas.
- `respan`: `state` se envía como el string de su JSON canónico
  (`canonical_json`), los mismos datos en otra forma, en lugar de un objeto.

Ningún adaptador obliga a cambiar el texto semántico. Si el modelo rechaza una
forma por una razón que no sea esa (por ejemplo, rechaza `choice` o `score`),
no se reescribe la formulación: las filas son `needs_review` y el modelo se
informa con esa cobertura o como incompleto.

### Prueba de contrato con un par sintético

Antes de la corrida sobre el corpus se permite **una** llamada por modelo con
un par **inventado** (sin títulos ni datos de la biblioteca) para comprobar que
el transporte funciona y ver el mensaje de error del proveedor. Sus respuestas
se descartan: no entran en ninguna métrica. Si revela que un adaptador debe
cambiar la forma del mensaje (no el texto), el cambio se anota en una fe de
erratas fechada de este fichero, con el hash nuevo, **antes** de tocar el
corpus. Con el corpus no se hace ninguna llamada de ensayo.

## Corpus, partición y formulaciones

Sin cambios respecto al v2, que es la referencia:

- Corpus: el JSONL de 100 pares (48 S, 52 N) con SHA-256
  `cf6a1f1cd5f6351cba79fa3b2d1066da33ccae488a4ca1e6a1c43fa8f5f80ae2`.
- Partición: estratificada por clase, semilla 539, ordenando los ids por
  `sha256("539:split:<id>")`; validación de 34 pares (16 S, 18 N) y
  entrenamiento de 66. Los ids son los del v2.
- Formulaciones: `direct_v1`, `master_v2`, `duration_v1`, `noul_same_v1`,
  `score_same_v1`, con los `question_hash` del v2. Cinco preguntas por llamada,
  una llamada por par (100 llamadas por modelo).
- Regla v2 del propietario como línea base: AUC 0.972 en validación.

## Métrica principal

Para cada modelo, **el AUC en validación de su candidata**, elegida en
entrenamiento como en el v2: la formulación con mayor AUC de
`p_same_effective` en los 66 pares de entrenamiento (empate: el orden de la
tabla del v2). La candidata es única por modelo y se juzga una sola vez, con el
IC 95 % del v2 (bootstrap de pares, 2000 remuestras, semilla 539, percentiles
2.5/97.5). Cada modelo puede tener una candidata distinta.

Para cada modelo se informa, además:

- la diferencia pareada AUC(candidata) − AUC(regla v2) en validación, con IC
  bootstrap pareado (mismas remuestras y semilla);
- el AUC de entrenamiento de la candidata;
- si pasaría los tres criterios de adopción del v2 (informativo; **ninguno
  adopta nada**: adoptar sigue exigiendo el criterio del v2 en su propio PR);
- el AUC de las cinco formulaciones en los 100 pares, con su cobertura
  (descriptivo, sin consecuencia en la decisión).

## Cobertura

Cobertura = fracción de filas (par × formulación) que no son `needs_review`
(error, abstención o confianza < 0.5). Se informa la de la candidata y la de
cada formulación. No entra en la métrica principal, porque `p_same_effective`
ya cuenta cada abstención como 0.5: un modelo que abstiene mucho paga en AUC.
Solo desempata (ver abajo).

## Fallos y abstenciones

Un fallo (HTTP, red, respuesta ilegible) o una abstención (`unknown`,
`uncertain`, confianza < 0.5, tipo de respuesta distinto del pedido) es
`needs_review`, con `p_same_effective = 0.5`. Sin modelo sustituto.

Política de reintentos, fijada antes de medir (distinta de la del v2, que no
reintentaba, porque los modelos `:free` limitan la tasa):

- Concurrencia 2 hilos.
- **429:** retroceso exponencial de 5, 10, 20, 40 y 60 s (hasta 5 reintentos por
  llamada; si el proveedor envía `Retry-After`, se espera lo mayor de ambos,
  con tope de 60 s). Si una llamada sigue en 429, queda como fallo `HTTP 429`
  y, **una sola vez al final de la corrida del modelo**, tras 60 s de pausa, se
  vuelve a pedir ese conjunto de pares. Es la única segunda pasada.
- **Error de red** (conexión, tiempo agotado, lectura): **un** reintento tras 2
  s. Si falla otra vez, fallo `red: …`.
- **Cualquier otro HTTP** (400, 401, 402, 404, 5xx): fallo sin reintento. El
  cuerpo de error del proveedor no se registra, solo el código.

**Corrida incompleta:** si más del 20 % de los pares del modelo terminan con un
fallo HTTP o de red tras esa política, el modelo se informa como **incompleto**,
con sus cifras tal cual y sin competir por «mejor». No hay modelo sustituto ni
repetición salvo la segunda pasada de arriba.

## Cómo se elige el «mejor» modelo

Entre los modelos **completos** (Jev incluido):

1. Se ordena por el AUC puntual de validación de la candidata, redondeado a
   pasos de 0.005. Empate dentro de ese redondeo: mayor cobertura de la
   candidata; si persiste, menor latencia media.
2. El primero es el líder. Para cada otro modelo completo se calcula
   AUC(líder) − AUC(otro) en validación con IC bootstrap **pareado** (mismos
   pares, mismas remuestras y semilla). El líder es **«mejor, distinguible»**
   solo si el límite inferior de ese IC es > 0 frente a todos los demás. Si no,
   se dice «mejor puntual, no distinguible de X» y no se declara ganador.
3. Frente a la regla v2: el líder **supera a la regla** solo si su AUC puntual es
   mayor y el límite inferior del IC pareado de AUC(líder) − AUC(regla) es > 0.
   Si no, se dice que ningún modelo ha demostrado superar a la regla, que sigue
   siendo la mejor opción para decidir.
4. Los IC son sin ajuste por comparaciones múltiples (4 modelos × una candidata):
   con n = 34 son anchos y la conclusión se redacta con esa cautela. Un modelo
   que gana en validación y pierde en los 100 pares se señala como reserva.

La cifra de «mejor» es sobre este corpus (pares de grabación, catálogo frente a
entrega); no se atribuye a DT-00, DT-01 o DT-02, igual que en el v2.

## Procedencia y ejecución

Desde `tools/`:

```
python -m jev_identity_bench.compare --pairs <corpus.jsonl> --out <directorio local> \
  --url http://localhost:20128/v1/systemone --key-file ~/.config/syncify-bench/omniroute.key \
  --reuse jev-1.13-free=<directorio de la corrida v2> \
  --model openrouter/antdigital/lingdt-decision-fast-1.0:free=none \
  --model openrouter/perplexity/pplx-decider-flash-v1.3:free=perplexity \
  --model openrouter/perplexity/pplx-decider-v1.3:free=perplexity \
  --model openrouter/respan/span-01-lite:free=respan \
  --concurrency 2 --seed 539 --bootstrap 2000
```

Cada fila guarda el modelo pedido y el resuelto, los hashes de pregunta y de
estado y la latencia (v1). Los resultados llevan títulos de la biblioteca: no se
versionan. Al issue va solo la tabla agregada, sin títulos ni datos de la
biblioteca. Los ficheros del v2 (`bench.py`, `questions.py`, `pairs.py`,
`stats.py`, `scripts/jev_systemone.py`) no se modifican, así que el
`.sha256` del v2 sigue verificando.

## Fe de erratas

(vacía a la fecha de congelación)

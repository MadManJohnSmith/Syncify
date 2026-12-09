# DT-M · Pre-registro del banco de identidad con jev-1.13-free

**Estado:** congelado el 2026-12-08, antes de la primera llamada al modelo.
**Issue:** #539 (DT-M). **Spec:** `docs/features/decisiones-tipadas.md`.
**ADR:** `docs/adr/0026-capa-de-decisiones-tipadas.md`.

Este documento fija el protocolo, las métricas, el criterio de adopción y la
partición antes de medir. Cambiarlo después invalida la corrida: se abre un
registro nuevo. No es una función de la app y no toca su código; el banco vive
fuera de las superficies de producto (tools/jev_identity_bench/), bajo la regla
de beta congelada de `AGENTS.md` y el corte de alcance de DT-M.

## Ruta de servicio y datos

- Ruta única: OpenCode System One, modelo `jev-1.13-free`, coste 0. Cliente
  existente: `scripts/jev_systemone.py`. Nada de OpenRouter/TypeSafe, nada de
  simulación presentada como Jev, nada de sustituir a Jev por otro modelo si
  falla.
- La clave se lee de `OPENCODE_API_KEY` o de un fichero 600 fuera del repo
  (`SYNCIFY_JEV_KEY_FILE`, por defecto `~/.config/opencode/oc_key.txt`). Nunca
  se imprime ni se versiona.
- Corpus: 24 pares etiquetados por el propietario el 2026-12-01 (13 S, 11 N),
  en la instantánea redactada del snapshot 2026-11-30 más rechazos reales del
  gate. El fichero fuente vive fuera del repo (caché de build del propietario);
  no contiene cuentas ni rutas. El banco lo recibe por ruta, no lo versiona.
- No hay otro corpus etiquetado de identidad en el repo. El formato de entrada
  admite JSONL genérico (id, left, right, label) para la exportación futura de
  DT-C.

## Estado que ve el modelo

Evidencia estructurada, nunca texto crudo:

- `catalog_item` y `delivered_item`: título y, si el par lo trae, duración en
  segundos.
- `derived`: diferencia de duración en segundos, palabras de variante
  detectadas en cada lado (la lista cerrada vive en
  `tools/jev_identity_bench/pairs.py`: acoustic, alt, alternate, demo, edit,
  instrumental, live, mix, mono, outtake, piano, re-recorded, rerecorded,
  remix, soundtrack, unplugged, 12", 7"), y si faltan duraciones.
- La aritmética y la detección de palabras las hace el código; al modelo le
  llegan categorías y números ya calculados.

Nota de revisión (2026-12-09, posterior a la corrida real del 2026-12-08): la
corrida usó la lista cerrada de `pairs.py`; este documento se alinea a ella. No
incluye «single version» porque el código lo trata como un caso de misma toma
(una versión single acortada de la misma toma), no como palabra de variante.
También se aclara el texto de `duration_v1`: una versión single acortada de la
misma toma puede contar como misma si el título no trae palabra de variante,
mientras que `edit` sigue siendo señal de otra toma. Ese cambio de wording
cambia su `question_hash`; los resultados locales de la corrida reportada
conservan el hash con el que se midió.

La política del propietario va en las instrucciones de la pregunta, no en el
estado. El estado es evidencia, no instrucciones.

## Preguntas (formulaciones)

Cada formulación es una pregunta tipada con id y versión; su `question_hash`
es el SHA-256 completo del JSON canónico de id, versión, etiquetas positivas y
pregunta, y el `state_hash` es el SHA-256 completo del estado canónico. Todas
las formulaciones de un par viajan en la misma petición (son independientes).

| id | tipo | qué mide |
|---|---|---|
| `direct_v1` | choice | ¿misma grabación? con la regla del propietario y un caso `unknown` explícito. |
| `master_v2` | choice | ¿mismo máster / misma firma sónica? enmarcado en audio, no en edición. |
| `duration_v1` | choice | ¿misma toma? pondera diferencia de duración frente a palabras de variante; una versión single acortada de la misma toma cuenta como misma si el título no trae palabra de variante; `uncertain` cuando las señales chocan. |
| `noul_same_v1` | noul | probabilidad continua de misma grabación (0 = seguro distinto, 1 = seguro mismo). |
| `score_same_v1` | score (5 anclas, 0–4) | escala ordinal de misma grabación; se normaliza a 0–1 dividiendo por 4. |

`p_same` por fila: probabilidad de la etiqueta positiva si la respuesta trae
distribución; si no, la confianza de la etiqueta elegida (o su complemento si
eligió la negativa); 0.5 si la etiqueta es `unknown`/`uncertain`. Para `noul`
es el valor; para `score`, la puntuación normalizada.

## Métricas

Etiqueta positiva: S. Cada par pesa igual.

- **Primaria:** AUC de `p_same` por formulación, con intervalo bootstrap del
  95 % (2000 remuestras, semilla 539, percentiles 2.5/97.5).
- **Secundarias:** exactitud a umbral 0.5, matriz de confusión, cobertura
  (fracción de filas que no son `needs_review`), ECE por formulación (descriptivo,
  no decisivo con n=24) y desacuerdo entre formulaciones por par.
- **Líneas base obligatorias:** azar 0.5; regla de frecuencia (mayoría, AUC 0.5);
  regla determinista v2 del propietario (S si |Δduración| ≤ 5 s y sin palabra
  de variante; abstención 0.5 si faltan duraciones o datos).
- **Fallo o abstención:** `needs_review`, sin reintento ni modelo sustituto.
  En la métrica primaria cuenta con `p_same` = 0.5 (neutro); en la secundaria
  "decididas" se excluye. Ambas cifras se reportan.

## Tamaño de muestra

Objetivo pre-registrado: media anchura del IC bootstrap ≤ 0.10 por formulación.
Con la anchura observada `w` a `n` pares, la estimación de pares necesarios es
`ceil(n · (w / 0.20)²)` (se redondea a múltiplos de 10). Se reporta por pregunta.
Suelo de adopción: 40 pares etiquetados, al menos 15 por clase en validación.

## Criterio de adopción

Ninguna formulación puede adoptarse con 24 pares: esta corrida es descriptiva
y cualquier orden entre preguntas es una pista, no verdad calibrada. Se adopta
una formulación solo si, en datos held-out, con n ≥ 40 y ≥ 15 por clase:

- el límite inferior del IC 95 % del AUC es ≥ 0.70, y
- el AUC puntual en validación es ≥ 0.80, y
- supera a la regla determinista v2 del propietario en el mismo conjunto.

Por debajo: se lee y NO se integra. La señal solo autoriza pasar a sombra
(avisos/orden), nunca ejecutar descartes ni fusiones.

## Partición fija

Estratificada por clase, semilla 539, regla: dentro de cada clase, ordenar los
ids por `sha256("539:split:<id>")` y mandar a validación los primeros
`max(4, ceil(n_clase / 3))`. La regla escala con el corpus para que una corrida
futura pueda cumplir el suelo de adopción; con 24 pares da 5 S y 4 N.

- **Validación (no se toca durante el ajuste):** S = 3, 16, 19, 20, 22; N = 7,
  8, 11, 21.
- **Entrenamiento:** S = 1, 4, 6, 10, 15, 18, 23, 24; N = 2, 5, 9, 12, 13, 14,
  17.

## Fase 5 (hill climb de umbrales)

Solo procede si el entrenamiento tiene ≥ 20 pares por clase y la validación ≥ 10
por clase. Con 24 pares (8 S + 7 N en entrenamiento, 5 + 4 en validación) **no
procede**: se reporta como no aplicable en vez de forzar un ajuste. Si en una
corrida futura procediera, se ajustaría solo el umbral de decisión (nunca el
modelo ni el wording) maximizando exactitud balanceada en entrenamiento, con
una única evaluación en validación y el criterio de adopción de arriba.

## Procedencia y reproducibilidad

Cada fila JSONL guarda: `run_id`, `timestamp_utc`, `pair_id`, `question_id`,
`question_version`, `question_hash`, `state_hash` (SHA-256 completos) y
longitud del estado (nunca el texto), `simulated`, `model_requested`,
`model_resolved` si el endpoint lo expone, `answer_type`, etiqueta, `p_same`,
`confidence`, distribución, `latency_ms`, `coste`, `billing`, `needs_review` y
`error`. Una fila por (par, pregunta). Una corrida con `--client simulated`
escribe `simulated: true` y `model_requested: simulated`: nunca se puede leer
como una corrida real.

Concurrencia acotada (8 hilos por defecto) sobre pares independientes. La
corrida real se hace fuera de CI y sus resultados no se versionan: van a un
directorio de estado local del propietario. El PR solo lleva el protocolo, la
herramienta y los tests; el informe agregado va en el cuerpo del PR.

Los tests del banco son deterministas y offline contra un cliente simulado; no
hacen red.

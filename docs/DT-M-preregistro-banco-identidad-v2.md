# DT-M · Pre-registro v2 del banco de identidad con jev-1.13-free

**Estado:** congelado el 2026-12-11, antes de la primera llamada al modelo con
este corpus. **Issue:** #539 (DT-M). **Sustituye a:** el criterio de partición y
de corpus de `docs/DT-M-preregistro-banco-identidad.md` (v1); el resto del v1
(ruta de servicio, estado que ve el modelo, preguntas, métricas, procedencia)
sigue vigente y no se repite aquí. **Hashes:**
`docs/DT-M-preregistro-banco-identidad-v2.sha256` (`sha256sum -c` desde la raíz).

La corrida de #658 usó 24 pares y no pudo adoptar nada: el suelo exige 40 pares
y 15 por clase en validación. Entre el 2026-12-01 y el 2026-12-02 el propietario
etiquetó más pares. Esta versión fija, antes de medir, el corpus ampliado, la
partición, la candidata única y el criterio. Cambiar cualquiera de esas cosas
invalida la corrida y abre un v3.

## Corpus

Un JSONL (`id`, `left`, `right`, `label`) fuera del repo, en el directorio de
estado local del propietario. Lleva títulos de su biblioteca: no se versiona ni
se cita. Su SHA-256 (de los bytes del fichero) queda en el `.sha256` y en
`run_meta.json` de la corrida.

Las etiquetas se cruzaron contra los ficheros locales del propietario. Las de
los lotes A a C coinciden entre dos fuentes cada una (el Markdown de respuestas
finales y el script de evaluación; los resultados guardados de B y C; las
correcciones del propietario a 31, 41, 42, 48 y 50). Las del lote D salen de una
sola fuente (los resultados guardados de su evaluación). Una corrección posterior
del propietario cambia el par 1 de S a N (el v1 lo contaba como S). Los pares sin
etiqueta se dejan fuera: 82, 85, 86 y 98.

| lote | ids | pares | S | N | en validación |
|---|---|---|---|---|---|
| A | 1–24 | 24 | 12 | 12 | 6 |
| B | 25–54 | 30 | 10 | 20 | 16 |
| C | 55–74 | 20 | 5 | 15 | 6 |
| D | 75–104 (sin 82, 85, 86, 98) | 26 | 21 | 5 | 6 |
| total | | 100 | 48 | 52 | 34 |

Lo que el corpus **no** es: no es la exportación de DT-C ni los estados de
DT-00/01/02 del spec. Son pares de grabación (catálogo frente a entrega) sin
artista ni servicio, más tres pares de artista (22–24) y uno de catálogo/entrega
(21) sin duraciones. Mide la pregunta «¿misma grabación?» que comparten esas
familias, no cada familia por separado: el informe lo dice así y no atribuye
cifras a DT-00, DT-01 o DT-02.

Dos formatos de par conviven: `Título (m:ss)` frente a `- Sufijo (m:ss)` (A, B) y
`Título [m:ss, año, álbum, pista n]` (C, D). El banco lee la duración de ambos.
La detección de palabras de variante mira solo el título, nunca el álbum: el
álbum «Live at …» o «Remixed …» describe el disco, no la grabación. Los títulos
sin metadatos no cambian respecto al v1.

### Sesgos conocidos del corpus

- El wording de `direct_v1` y la regla v2 del propietario se escribieron mirando
  el lote A (la «regla deducida» de las respuestas del 2026-12-01). El lote A es
  de desarrollo, no de held-out. Los lotes B, C y D llegaron después, por
  tandas, con la regla ya fijada.
- Los lotes salen de muestreos del propietario con criterios distintos (B: pares
  con sufijo de edición; C: duración igual o muy distinta, años lejanos; D:
  remasters y reediciones entre álbumes). No son una muestra aleatoria de su
  biblioteca: el AUC mide separación en este corpus, no prevalencia real.
- D tiene 21 S frente a 5 N. Su AUC es poco estable y se informa sin más peso.

## Partición fija

La regla de v1, sin cambios: estratificada por clase, semilla 539; dentro de cada
clase se ordenan los ids por `sha256("539:split:<id>")` y los primeros
`max(4, ceil(n_clase / 3))` van a validación. Con este corpus: 16 S y 18 N en
validación, 32 S y 34 N en entrenamiento.

- **Validación S:** 3, 16, 19, 28, 29, 30, 31, 52, 60, 66, 72, 81, 89, 93, 96, 101.
- **Validación N:** 7, 8, 11, 32, 34, 37, 38, 44, 45, 48, 49, 50, 51, 54, 59,
  65, 70, 80.
- Todo lo demás es entrenamiento.

El suelo de adopción (40 pares y 15 por clase en validación) se cumple. La fase
de umbral (v1, fase 5) también procede: ≥ 20 por clase en entrenamiento y ≥ 10 en
validación.

## Línea base

Regla determinista v2 del propietario, tal como la implementa el banco: puntúa
1 (S) si |Δduración| ≤ 5 s y ni el título del catálogo ni el de la entrega
llevan palabra de la lista cerrada de variantes; 0 (N) en otro caso; 0.5
(abstención) si falta una duración (pares 21–24). Coincide con
`rule_v2.py` del propietario en los 50 pares de los lotes A y B que tienen
duraciones (0 discrepancias).

La línea base no depende del modelo y se midió **antes** de congelar, sobre este
corpus: AUC 0.886 en los 100 pares, 0.972 en validación (34 pares, 0
abstenciones, exactitud 0.971) y 0.838 en entrenamiento. Se declara porque
decide cuánto pide el criterio de adopción: superar 0.972 en validación deja
poco margen. No se cambia el criterio por eso.

## Candidata única y criterio de adopción

Cinco formulaciones (`direct_v1`, `master_v2`, `duration_v1`, `noul_same_v1`,
`score_same_v1`), con estos `question_hash`:

| id | question_hash |
|---|---|
| `direct_v1` | `dc05aaabd4887613343145c9b747bb9d9816ba0c2ce899503e8cf5489a5470e1` |
| `master_v2` | `09beaf6f151765dbbfcfca5f9f6fb5f62a9c05825c170db0fa34ab6efec59588` |
| `duration_v1` | `5245fa98aee99961ec1bde1f75b6e7d3f519bf3b0cafe7ee75f06840753301f5` |
| `noul_same_v1` | `b0b1d658a79604a3a0796fa7a9ebc1750ac1144925836c4dd414dbad18c3b42a` |
| `score_same_v1` | `2475da8b7333f3a7207c682a36537a99f829fc2e7ff52b87664354c0a86b7443` |

Para no elegir la mejor de cinco mirando validación:

1. **Candidata:** la formulación con mayor AUC en entrenamiento (`p_same_effective`;
   empate: el orden de la tabla). Es la única que se juzga.
2. **Se adopta** si, en validación (n = 34, una sola evaluación):
   - el límite inferior del IC 95 % del AUC (bootstrap de pares, 2000
     remuestras, semilla 539, percentiles 2.5/97.5) es ≥ 0.70, y
   - el AUC puntual es ≥ 0.80, y
   - el AUC puntual es estrictamente mayor que el de la regla v2 sobre los mismos
     34 pares.
3. Adoptar significa solo pasar a sombra (avisos u orden de revisión). Ninguna
   formulación ejecuta descartes ni fusiones.
4. Las otras cuatro formulaciones se informan con su AUC (con IC) en los 100
   pares, sin consecuencia sobre la decisión.

Informativo, sin peso en la decisión:

- **Diferencia pareada** AUC(candidata) − AUC(regla) en validación con IC
  bootstrap pareado (mismas remuestras y semilla). Con n = 34 el IC es ancho;
  se muestra para que un empate técnico no se lea como victoria.
- **Punto de operación:** exactitud y exactitud balanceada de la candidata a
  0.5 y al umbral del hill climb (único ajuste: maximiza exactitud balanceada
  en entrenamiento; desempate por el umbral más bajo; una evaluación en
  validación), frente a la regla v2 con su decisión S/N, en validación.
- **Sensibilidad sin el lote A:** AUC e IC de la candidata y de la regla en la
  validación sin los pares del lote A. Si el AUC puntual queda < 0.80 donde el
  global pasaba, el informe lo señala como reserva de contaminación; el
  veredicto pre-registrado no cambia.
- **Descriptivo por grupo:** AUC de la candidata y de la regla por lote (A–D) y
  por pares con y sin duraciones, con n y recuento de S.
- Cobertura (fracción de filas que no son `needs_review`), por formulación.

## Fallos y abstenciones

Como en el v1: un fallo o una abstención son `needs_review`, `p_same` neutro de
0.5 en la métrica primaria, sin reintento, sin modelo sustituto. Se informan la
cobertura y la exactitud de las filas decididas.

Contingencia de infraestructura, fijada antes de medir: se llama con 4 hilos
(el v1 usaba 8) para no provocar límites de tasa. Si más del 20 % de las
filas fallan por HTTP o red (no por abstención del modelo), la corrida se
declara inválida por infraestructura, se informa completa tal cual, y se permite
**una** repetición íntegra con 1 hilo. El informe de adopción usa la repetición
solo en ese caso y dice que hubo dos corridas. En cualquier otro caso la primera
corrida es la única.

## Procedencia y ejecución

Corrida real (fuera de CI), desde `tools/`:

```
python -m jev_identity_bench --pairs <corpus.jsonl> --out <directorio local> \
  --client real --concurrency 4 --seed 539 --bootstrap 2000 \
  --strata "A=1-24,B=25-54,C=55-74,D=75-104" --development-stratum A
```

`run_meta.json` guarda el commit, el SHA-256 del corpus, el número de pares y
los `question_hash`; cada fila guarda el modelo pedido, el modelo resuelto, los
hashes de pregunta y de estado y el coste (v1). Los resultados no se versionan.
Al issue va solo el informe agregado: recuentos, AUC con IC y cobertura, sin
títulos ni datos de la biblioteca.
